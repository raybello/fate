//! Roadside and landmark props of the open world (FATE-128): power lines,
//! guard rails on bends, signs, wrecks, fences and the outposts at points of
//! interest, placed along the road network as a pure function of the seed
//! (`data/roadside.ron`).
//!
//! The props are foliage species of kind [`FoliageKind::Prop`](crate::foliage::FoliageKind)
//! (`data/foliage.ron` gives each its model and collider), and
//! [`crate::foliage::scatter_cell`] adds the ones whose base falls in a cell
//! to that cell's instances, after the scattered plants. So they collide,
//! stream and are dug away like rocks, the same on the server and every
//! client and tier, with no new machinery in the simulation.
//!
//! The whole layout is made once per world from the road network (a few
//! thousand props) and kept ([`layout`]); a cell then only looks its props
//! up. Every draw comes from streams keyed by the seed and the road, so a
//! road's props never depend on another road's. Trigonometry is `libm`'s,
//! so every platform places the same.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use fate_core::rng::{self, Rng};
use fate_core::{Vec2, Vec3, WorldPos};
use serde::Deserialize;

use crate::foliage::{FoliageCell, FoliageInstance, FoliageParams, cell_of};
use crate::roads::{Road, RoadNetwork};
use crate::voxel::{I64Vec3, Material};
use crate::worldgen::{Biome, Generator};

/// `power` in `data/roadside.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerParams {
    /// The pylon species.
    pub pylon: String,
    /// The grid point terminal species, at an outpost's end of a line.
    pub terminal: String,
    /// Pylon spacing along the road, m.
    pub spacing_m: f32,
    /// Distance from the road's centre line, m.
    pub offset_m: f32,
    /// Steepest ground a pylon stands on (rise over run).
    pub max_slope: f32,
    /// Where the wires hang on the pylon, across the line, m.
    pub attach_across_m: Vec<f32>,
    /// See `attach_across_m`: heights, m.
    pub attach_height_m: Vec<f32>,
    /// Sag at mid-span per metre of span.
    pub sag: f32,
    /// The terminal's distance from the outpost, m.
    pub terminal_m: f32,
}

/// `rails` in `data/roadside.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RailParams {
    /// The rail species (a 4 m segment).
    pub rail: String,
    /// A bend that turns more than this within `window_m` gets rails, deg.
    pub min_turn_deg: f32,
    /// See `min_turn_deg`, m.
    pub window_m: f32,
    /// Distance from the centre line, m.
    pub offset_m: f32,
    /// Segment length, m.
    pub segment_m: f32,
    /// A fill higher than this above the ground gets rails too, m.
    pub drop_m: f32,
}

/// `signs` in `data/roadside.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignParams {
    /// The sign species.
    pub sign: String,
    /// Distance from each road end, m.
    pub end_m: f32,
    /// One more in every stretch this long, m.
    pub every_m: f32,
    /// Distance from the centre line, m.
    pub offset_m: f32,
}

/// `wrecks` in `data/roadside.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WreckParams {
    /// The wreck species.
    pub wreck: String,
    /// Wrecks per kilometre of road.
    pub per_km: f32,
    /// Distance from the centre line, m.
    pub offset_min_m: f32,
    /// See `offset_min_m`.
    pub offset_max_m: f32,
}

/// `fences` in `data/roadside.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FenceParams {
    /// The fence species (a 4 m segment).
    pub fence: String,
    /// Runs per kilometre of road through the plains.
    pub per_km: f32,
    /// Run length, m.
    pub run_min_m: f32,
    /// See `run_min_m`.
    pub run_max_m: f32,
    /// Distance from the centre line, m.
    pub offset_m: f32,
    /// Segment length, m.
    pub segment_m: f32,
}

/// `outposts` in `data/roadside.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutpostParams {
    /// The shack species.
    pub shack: String,
    /// The lookout tower species.
    pub tower: String,
    /// The chain-link fence species (a 10 m panel).
    pub chain: String,
    /// The concrete barrier species.
    pub barrier: String,
    /// No trees or rocks within this of the outpost, m.
    pub clear_m: f32,
}

/// One kind of stray item in `strays.items` of `data/roadside.ron`: little
/// groups of it lie along the roads.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StrayItem {
    /// The species (kind Litter, or Prop for the tall ones).
    pub species: String,
    /// Groups per kilometre of road at a biome weight of 1.
    pub per_km: f32,
    /// Biome weights: how many of `per_km` stay in the plains, the rocky
    /// hills and the mesas (0 to 1).
    pub plains: f32,
    /// See `plains`.
    pub hills: f32,
    /// See `plains`.
    pub mesa: f32,
    /// A group's distance from the centre line, m.
    pub offset_min_m: f32,
    /// See `offset_min_m`.
    pub offset_max_m: f32,
    /// Items in a group.
    pub count_min: u32,
    /// See `count_min`.
    pub count_max: u32,
    /// How far a group's items lie from its centre, m.
    pub spread_m: f32,
    /// Steepest ground it lies on (rise over run).
    pub max_slope: f32,
    /// Turned to face the road (signs, billboards, fences); otherwise any
    /// way.
    pub face_road: bool,
}

/// `strays.camps` of `data/roadside.ron`: abandoned camps off the road.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CampParams {
    /// Camps per kilometre of road.
    pub per_km: f32,
    /// A camp's distance from the centre line, m.
    pub offset_min_m: f32,
    /// See `offset_min_m`.
    pub offset_max_m: f32,
    /// The tarp shelter species.
    pub tarp: String,
    /// The fire pit species, in the middle.
    pub fire: String,
    /// What else lies about a camp, a few of them drawn per camp.
    pub extras: Vec<String>,
    /// Extras per camp.
    pub extras_min: u32,
    /// See `extras_min`.
    pub extras_max: u32,
    /// How far the shelter and extras are from the fire, m.
    pub radius_m: f32,
    /// No trees or rocks within this of the fire, m.
    pub clear_m: f32,
    /// Steepest ground for a camp (rise over run).
    pub max_slope: f32,
}

/// `strays` of `data/roadside.ron`: world dressing, the stray items of a
/// world gone to ruin.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StrayParams {
    /// Item kinds along the roads.
    pub items: Vec<StrayItem>,
    /// Camps.
    pub camps: CampParams,
}

/// `data/roadside.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadsideParams {
    /// Format version (1).
    pub version: u32,
    /// Power lines.
    pub power: PowerParams,
    /// Guard rails.
    pub rails: RailParams,
    /// Signs.
    pub signs: SignParams,
    /// Wrecks.
    pub wrecks: WreckParams,
    /// Fences.
    pub fences: FenceParams,
    /// Outposts.
    pub outposts: OutpostParams,
    /// Stray items and camps.
    pub strays: StrayParams,
}

impl RoadsideParams {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: RoadsideParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        if p.power.attach_across_m.len() != p.power.attach_height_m.len() {
            return Err("power: attach_across_m and attach_height_m differ in length".into());
        }
        if p.power.spacing_m <= 0.0 || p.rails.segment_m <= 0.0 || p.fences.segment_m <= 0.0 {
            return Err("spacings must be positive".into());
        }
        for it in &p.strays.items {
            if it.count_min > it.count_max || it.offset_min_m > it.offset_max_m {
                return Err(format!("strays: {}: a min above its max", it.species));
            }
        }
        let c = &p.strays.camps;
        if c.extras_min > c.extras_max || c.offset_min_m > c.offset_max_m {
            return Err("strays.camps: a min above its max".into());
        }
        Ok(p)
    }

    /// The compiled-in file: parsed natively, and on wasm32 built by code
    /// `build.rs` generates from it (no deserializer in the browser build).
    pub fn builtin() -> &'static RoadsideParams {
        static P: OnceLock<RoadsideParams> = OnceLock::new();
        P.get_or_init(|| {
            #[cfg(target_arch = "wasm32")]
            {
                generated()
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                RoadsideParams::parse(include_str!("../../../data/roadside.ron"))
                    .expect("data/roadside.ron is valid")
            }
        })
    }
}

/// `data/roadside.ron` as code, from `build.rs`.
#[allow(clippy::all)]
pub fn generated() -> RoadsideParams {
    include!(concat!(env!("OUT_DIR"), "/roadside_data.rs"))
}

/// One power line: its pylons in order, each its base and the line's
/// direction there (unit, flat). Cables hang between neighbours.
#[derive(Clone, Debug, PartialEq)]
pub struct PowerLine {
    /// Pylon bases, on the ground.
    pub pylons: Vec<Vec3>,
    /// The line's direction at each pylon (flat, unit).
    pub dirs: Vec<Vec2>,
}

/// The roadside props of one world.
#[derive(Clone, Debug, Default)]
pub struct RoadsideLayout {
    /// Props by foliage cell, each list in a fixed order.
    pub cells: BTreeMap<FoliageCell, Vec<FoliageInstance>>,
    /// The power lines, for the clients' cables.
    pub lines: Vec<PowerLine>,
    /// Ground kept clear of trees and rocks: centre and radius, m, by the
    /// foliage cells each touches.
    clear: BTreeMap<FoliageCell, Vec<(Vec2, f32)>>,
    /// How many props of each species, for stats and tests.
    pub counts: BTreeMap<u16, usize>,
    /// The landmarks ([`crate::landmarks`]), in kind order.
    pub landmarks: Vec<crate::landmarks::LandmarkSite>,
}

impl RoadsideLayout {
    /// Whether `(x, z)` is ground kept clear for a prop (no tree or rock).
    pub fn cleared(&self, cell: FoliageCell, x: f32, z: f32) -> bool {
        self.clear.get(&cell).is_some_and(|v| {
            v.iter()
                .any(|(c, r)| (Vec2::new(x, z) - *c).length_squared() < r * r)
        })
    }

    /// Every prop, cell by cell.
    pub fn len(&self) -> usize {
        self.cells.values().map(Vec::len).sum()
    }

    /// True with no props (a mission world).
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }
}

/// The layout of `g`'s world: made on first use and kept for the last few
/// worlds (the simulation and the client view share it). Empty for a world
/// without roads.
pub fn layout(g: &Generator) -> Arc<RoadsideLayout> {
    static CACHE: Mutex<Vec<(u64, u32, Arc<RoadsideLayout>)>> = Mutex::new(Vec::new());
    let key = (g.seed, g.gen_version());
    if g.roads().is_none() {
        return Arc::new(RoadsideLayout::default());
    }
    {
        let c = CACHE.lock().expect("roadside cache");
        if let Some((_, _, l)) = c.iter().find(|(s, v, _)| (*s, *v) == key) {
            return l.clone();
        }
    }
    let l = Arc::new(build(
        g,
        RoadsideParams::builtin(),
        FoliageParams::builtin(),
    ));
    let mut c = CACHE.lock().expect("roadside cache");
    if c.len() >= 4 {
        c.remove(0);
    }
    c.push((key.0, key.1, l.clone()));
    l
}

/// The stream id of roadside draws, mixed with the road.
const ROADSIDE_STREAM: u64 = 0x0f01_1a6e_5e1d;

/// The stream id of stray item draws, mixed with the road.
const STRAY_STREAM: u64 = 0x0f01_57a7_0017;

/// A uniform draw in [0, 1) from 24 bits.
fn unit01(r: &mut impl Rng) -> f32 {
    (r.next_u64() >> 40) as f32 / (1u32 << 24) as f32
}

/// The left normal of flat direction `d`.
fn left(d: Vec2) -> Vec2 {
    Vec2::new(-d.y, d.x)
}

/// The yaw (about +Y) that turns a model's +X along flat direction `d`.
fn yaw_along(d: Vec2) -> f32 {
    libm::atan2f(-d.y, d.x)
}

/// A road as arc-length samples: position, height, direction and whether in
/// a tunnel, at distance `s` along it.
struct Walk<'a> {
    road: &'a Road,
    /// Cumulative length at each point.
    at: Vec<f32>,
}

impl<'a> Walk<'a> {
    fn new(road: &'a Road) -> Self {
        let mut at = Vec::with_capacity(road.points.len());
        let mut s = 0.0;
        for (i, p) in road.points.iter().enumerate() {
            if i > 0 {
                s += (p.pos - road.points[i - 1].pos).length();
            }
            at.push(s);
        }
        Self { road, at }
    }

    fn length(&self) -> f32 {
        self.at.last().copied().unwrap_or(0.0)
    }

    /// Position, road height, flat direction and tunnel at distance `s`.
    fn sample(&self, s: f32) -> (Vec2, f32, Vec2, bool) {
        let pts = &self.road.points;
        let i = match self.at.binary_search_by(|v| v.total_cmp(&s)) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
        .min(pts.len().saturating_sub(2));
        let (a, b) = (pts[i], pts[(i + 1).min(pts.len() - 1)]);
        let seg = (self.at[(i + 1).min(pts.len() - 1)] - self.at[i]).max(1e-3);
        let t = ((s - self.at[i]) / seg).clamp(0.0, 1.0);
        let d = (b.pos - a.pos).normalize_or(Vec2::X);
        (
            a.pos + (b.pos - a.pos) * t,
            a.h + (b.h - a.h) * t,
            d,
            a.tunnel || b.tunnel,
        )
    }

    /// How much the road turns between `s - w/2` and `s + w/2`, rad, signed
    /// (positive: turning left).
    fn turn(&self, s: f32, w: f32) -> f32 {
        let (_, _, d0, _) = self.sample((s - w * 0.5).max(0.0));
        let (_, _, d1, _) = self.sample((s + w * 0.5).min(self.length()));
        libm::atan2f(d0.x * d1.y - d0.y * d1.x, d0.dot(d1))
    }
}

/// Places props into a layout (and [`crate::landmarks`]).
pub(crate) struct Builder<'a> {
    pub(crate) g: &'a Generator,
    fp: &'a FoliageParams,
    out: RoadsideLayout,
    sea: f32,
}

impl Builder<'_> {
    fn species(&self, id: &str) -> Option<u16> {
        self.fp
            .species
            .iter()
            .position(|s| s.id == id)
            .map(|i| i as u16)
    }

    /// Dry, above the sea, not on the road surface or in a river.
    pub(crate) fn dry(&self, x: f32, z: f32) -> bool {
        let c = self.g.column(x, z);
        c.height >= self.sea + 0.5 && c.water.is_none() && c.river < 0.2
    }

    fn slope(&self, x: f32, z: f32) -> f32 {
        let sx = (self.g.column(x + 1.0, z).height - self.g.column(x - 1.0, z).height) * 0.5;
        let sz = (self.g.column(x, z + 1.0).height - self.g.column(x, z - 1.0).height) * 0.5;
        (sx * sx + sz * sz).sqrt()
    }

    /// Places species `id` at `(x, z)` on the ground (or at `h`), turned by
    /// `yaw`. Returns whether it was placed.
    pub(crate) fn put(&mut self, id: &str, x: f32, z: f32, h: Option<f32>, yaw: f32) -> bool {
        let Some(si) = self.species(id) else {
            return false;
        };
        if !self.footprint_clear(si, x, z, yaw) {
            return false;
        }
        let h = h.unwrap_or_else(|| self.g.column(x, z).height);
        let cell = cell_of(self.fp, x, z);
        self.out
            .cells
            .entry(cell)
            .or_default()
            .push(FoliageInstance {
                species: si,
                pos: WorldPos::new(I64Vec3::ZERO, Vec3::new(x, h, z)),
                yaw,
                scale: 1.0,
            });
        *self.out.counts.entry(si).or_default() += 1;
        true
    }

    /// Whether species `si`'s collider at `(x, z)` turned by `yaw` keeps
    /// off every road's asphalt and shoulder: its footprint's edges, every
    /// half metre, all lie outside the band.
    fn footprint_clear(&self, si: u16, x: f32, z: f32, yaw: f32) -> bool {
        let Some(net) = self.g.roads() else {
            return true;
        };
        let band = net.params.width_m * 0.5 + net.params.shoulder_m;
        footprint(&self.fp.species[si as usize], x, z, yaw)
            .iter()
            .all(|p| net.nearest(*p).is_none_or(|h| h.dist > band))
    }

    /// The biome weight of a stray item at `(x, z)`.
    fn biome_weight(&self, it: &StrayItem, x: f32, z: f32) -> f32 {
        match self.g.column(x, z).biome {
            Biome::Plains => it.plains,
            Biome::RockyHills => it.hills,
            Biome::Mesa => it.mesa,
        }
    }

    /// Dry, gentle enough, off every road and clear of the props placed so
    /// far: ground a stray item can lie on.
    fn free(&self, net: &RoadNetwork, p: Vec2, max_slope: f32) -> bool {
        self.dry(p.x, p.y)
            && self.g.column(p.x, p.y).surface != Material::Asphalt
            && self.slope(p.x, p.y) <= max_slope
            && self.off_roads(net, p, 0.5)
            && !self.out.cleared(cell_of(self.fp, p.x, p.y), p.x, p.y)
    }

    /// Keeps a circle clear of trees and rocks.
    pub(crate) fn clear(&mut self, c: Vec2, r: f32) {
        let (a, b) = (
            cell_of(self.fp, c.x - r, c.y - r),
            cell_of(self.fp, c.x + r, c.y + r),
        );
        for cz in a.1..=b.1 {
            for cx in a.0..=b.0 {
                self.out.clear.entry((cx, cz)).or_default().push((c, r));
            }
        }
    }

    /// Off the asphalt of every road (props beside one road must not stand
    /// on another).
    pub(crate) fn off_roads(&self, net: &RoadNetwork, p: Vec2, margin: f32) -> bool {
        let half = net.params.width_m * 0.5 + net.params.shoulder_m;
        net.nearest(p).is_none_or(|h| h.dist > half + margin)
            && self.g.route_clearance(p) > 4.0 + margin
    }
}

/// Points along the edges of species `s`'s collider footprint at `(x, z)`
/// turned by `yaw`, every half metre (its centre only without a collider).
pub fn footprint(s: &crate::foliage::FoliageSpecies, x: f32, z: f32, yaw: f32) -> Vec<Vec2> {
    use crate::foliage::FoliageCollider;
    let (hx, hz) = match s.collider {
        Some(FoliageCollider::Box { half_m, .. }) => (half_m.0, half_m.2),
        Some(FoliageCollider::Ball { radius_m, .. } | FoliageCollider::Trunk { radius_m, .. }) => {
            (radius_m, radius_m)
        }
        None => (0.0, 0.0),
    };
    // A turn of `yaw` about +Y takes +X to (cos, −sin) and +Z to (sin, cos).
    let (sn, cs) = (libm::sinf(yaw), libm::cosf(yaw));
    let at = |u: f32, v: f32| Vec2::new(x + u * cs + v * sn, z - u * sn + v * cs);
    let mut out = vec![Vec2::new(x, z)];
    let steps = |len: f32| ((2.0 * len / 0.5).ceil() as i32).max(1);
    let (nx, nz) = (steps(hx), steps(hz));
    for i in 0..=nx {
        let u = -hx + 2.0 * hx * i as f32 / nx as f32;
        out.push(at(u, -hz));
        out.push(at(u, hz));
    }
    for k in 0..=nz {
        let v = -hz + 2.0 * hz * k as f32 / nz as f32;
        out.push(at(-hx, v));
        out.push(at(hx, v));
    }
    out
}

/// Builds the layout of `g`'s world with the given parameters.
pub fn build(g: &Generator, p: &RoadsideParams, fp: &FoliageParams) -> RoadsideLayout {
    let Some(net) = g.roads() else {
        return RoadsideLayout::default();
    };
    let mut b = Builder {
        g,
        fp,
        out: RoadsideLayout::default(),
        sea: g.params().sea_level_m,
    };
    power(&mut b, net, p);
    for (ri, road) in net.roads.iter().enumerate() {
        let walk = Walk::new(road);
        let mut r = rng::stream(
            g.seed ^ (ri as u64).wrapping_mul(0x9e37_79b9),
            ROADSIDE_STREAM,
        );
        rails(&mut b, net, &walk, &p.rails);
        signs(&mut b, net, &walk, &p.signs);
        wrecks(&mut b, net, &walk, &p.wrecks, &mut r);
        fences(&mut b, net, &walk, &p.fences, &mut r);
    }
    outposts(&mut b, net, p);
    // Landmarks last, so no roadside prop's draws move with them.
    b.out.landmarks =
        crate::landmarks::place(&mut b, net, crate::landmarks::LandmarkParams::builtin());
    // Stray items after the landmarks, from their own streams, so the props
    // and landmarks above keep their places and order in every cell, and
    // strays keep off the landmarks' cleared ground.
    for (ri, road) in net.roads.iter().enumerate() {
        let walk = Walk::new(road);
        let mut r = rng::stream(g.seed ^ (ri as u64).wrapping_mul(0x9e37_79b9), STRAY_STREAM);
        camps(&mut b, net, &walk, &p.strays.camps, &mut r);
        strays(&mut b, net, &walk, &p.strays.items, &mut r);
    }
    b.out
}

/// Power lines: the mission road from the town to the settlement, and each
/// road from the settlement to an outpost, ending at its grid point.
fn power(b: &mut Builder, net: &RoadNetwork, p: &RoadsideParams) {
    let pp = &p.power;
    let g = b.g;
    // The settlement's world position (a `WorldPos` keeps only the offset
    // within its chunk in `local`).
    let settle = g.settlement();
    let settle = settle.chunk.as_vec3() * fate_core::CHUNK_SIZE + settle.local;
    let settle = Vec2::new(settle.x, settle.z);
    let town_r = g.params().town.radius_m;
    let pad_r = g.params().settlement.pad_radius_m;
    // The trunk: along the straight mission road, on its left, from the
    // town's edge to the pad's.
    let d = (settle).normalize_or(Vec2::X);
    let (from, to) = (town_r + 20.0, settle.length() - pad_r - 12.0);
    let mut pts = Vec::new();
    let mut s = from;
    while s <= to {
        let c = d * s + left(d) * pp.offset_m;
        pts.push((c, d));
        s += pp.spacing_m;
    }
    line(b, net, pp, &pts);
    // Branches: each road leaving the settlement for an outpost.
    for (ri, road) in net.roads.iter().enumerate() {
        let (near, far) = match (road.from, road.to) {
            (1, o) if o >= 2 => (true, o),
            (o, 1) if o >= 2 => (false, o),
            _ => continue,
        };
        let walk = Walk::new(road);
        let len = walk.length();
        let side = if (g.seed ^ ri as u64) & 1 == 0 {
            1.0
        } else {
            -1.0
        };
        let mut pts = Vec::new();
        let mut s = pad_r + 30.0;
        while s < len - 30.0 {
            let at = if near { s } else { len - s };
            let (c, _, dir, tunnel) = walk.sample(at);
            let dir = if near { dir } else { -dir };
            if tunnel {
                // A line never crosses a tunnel: it ends there.
                break;
            }
            pts.push((c + left(dir) * pp.offset_m * side, dir));
            s += pp.spacing_m;
        }
        let before = b.out.lines.len();
        line(b, net, pp, &pts);
        // The grid point at the outpost, if the line's last run reached
        // within two spans of it.
        let reached = b.out.lines[before..]
            .last()
            .and_then(|l| l.pylons.last())
            .is_some_and(|t| {
                (Vec2::new(t.x, t.z) - net.pois[far]).length() < pp.spacing_m * 2.0 + pp.offset_m
            });
        if reached {
            let poi = net.pois[far];
            let (_, _, dir, _) = walk.sample(if near { len } else { 0.0 });
            let dir = if near { dir } else { -dir };
            let t = poi - dir * pp.terminal_m + left(dir) * 7.0 * side;
            if b.dry(t.x, t.y) && b.off_roads(net, t, 1.0) {
                b.put(&pp.terminal, t.x, t.y, None, yaw_along(dir));
                b.clear(t, 3.0);
            }
        }
    }
}

/// Places a line's pylons where the ground allows and records the line (in
/// runs between gaps). Returns how many were placed.
fn line(b: &mut Builder, net: &RoadNetwork, pp: &PowerParams, pts: &[(Vec2, Vec2)]) -> usize {
    let mut run = PowerLine {
        pylons: Vec::new(),
        dirs: Vec::new(),
    };
    let mut placed = 0;
    let flush = |b: &mut Builder, run: &mut PowerLine| {
        if run.pylons.len() >= 2 {
            b.out.lines.push(std::mem::replace(
                run,
                PowerLine {
                    pylons: Vec::new(),
                    dirs: Vec::new(),
                },
            ));
        } else {
            run.pylons.clear();
            run.dirs.clear();
        }
    };
    for &(c, d) in pts {
        let ok = b.dry(c.x, c.y) && b.slope(c.x, c.y) <= pp.max_slope && b.off_roads(net, c, 4.0);
        if !ok {
            flush(b, &mut run);
            continue;
        }
        // The model's arms run along its X: across the line.
        let yaw = yaw_along(left(d));
        if b.put(&pp.pylon, c.x, c.y, None, yaw) {
            b.clear(c, 5.0);
            run.pylons
                .push(Vec3::new(c.x, b.g.column(c.x, c.y).height, c.y));
            run.dirs.push(d);
            placed += 1;
        }
    }
    flush(b, &mut run);
    placed
}

/// Guard rails on the outside of sharp bends and along high fills.
fn rails(b: &mut Builder, net: &RoadNetwork, walk: &Walk, rp: &RailParams) {
    let len = walk.length();
    let min_turn = rp.min_turn_deg.to_radians();
    let mut s = 30.0;
    while s < len - 30.0 {
        let (c, h, d, tunnel) = walk.sample(s);
        let turn = walk.turn(s, rp.window_m);
        let ground =
            b.g.column(c.x + left(d).x * 9.0, c.y + left(d).y * 9.0)
                .height;
        let ground_r =
            b.g.column(c.x - left(d).x * 9.0, c.y - left(d).y * 9.0)
                .height;
        let drop_l = h - ground > rp.drop_m;
        let drop_r = h - ground_r > rp.drop_m;
        if !tunnel {
            // The outside of a bend: right when turning left.
            let sides: [(bool, f32); 2] = [
                (turn.abs() > min_turn && turn > 0.0 || drop_r, -1.0),
                (turn.abs() > min_turn && turn < 0.0 || drop_l, 1.0),
            ];
            for (want, side) in sides {
                if !want {
                    continue;
                }
                let at = c + left(d) * rp.offset_m * side;
                // Not where another road joins.
                if net
                    .nearest(at)
                    .is_some_and(|hh| hh.dist < rp.offset_m - 0.5)
                {
                    continue;
                }
                b.put(&rp.rail, at.x, at.y, Some(h), yaw_along(d));
            }
        }
        s += rp.segment_m;
    }
}

/// Signs near each road end and along long stretches, facing the traffic on
/// the right.
fn signs(b: &mut Builder, net: &RoadNetwork, walk: &Walk, sp: &SignParams) {
    let len = walk.length();
    if len < sp.end_m * 2.0 + 10.0 {
        return;
    }
    let mut at = vec![(sp.end_m, 1.0f32), (len - sp.end_m, -1.0)];
    let mut s = sp.every_m;
    while s < len - sp.every_m * 0.5 {
        at.push((s, if (at.len() & 1) == 0 { 1.0 } else { -1.0 }));
        s += sp.every_m;
    }
    for (s, way) in at {
        let (c, h, d, tunnel) = walk.sample(s);
        if tunnel {
            continue;
        }
        // Traffic going `way` along the road keeps right; the sign stands on
        // its right and faces it (the model's face is its +Z).
        let dir = d * way;
        let p = c - left(dir) * sp.offset_m;
        if !b.off_roads(net, p, 0.0) {
            continue;
        }
        // +X across the road turns the face (+Z) towards the traffic.
        if b.put(&sp.sign, p.x, p.y, Some(h), yaw_along(left(dir))) {
            b.clear(p, 1.5);
        }
    }
}

/// Wrecks pushed off the road.
fn wrecks(b: &mut Builder, net: &RoadNetwork, walk: &Walk, wp: &WreckParams, r: &mut impl Rng) {
    let len = walk.length();
    let expect = wp.per_km * len / 1000.0;
    let n = expect.floor() as u32 + u32::from(unit01(r) < expect.fract());
    for _ in 0..n {
        let (u, side, off, turn) = (unit01(r), unit01(r), unit01(r), unit01(r));
        let s = 40.0 + u * (len - 80.0).max(0.0);
        let (c, _, d, tunnel) = walk.sample(s);
        if tunnel {
            continue;
        }
        let side = if side < 0.5 { 1.0 } else { -1.0 };
        let p = c + left(d) * side * (wp.offset_min_m + off * (wp.offset_max_m - wp.offset_min_m));
        if !b.dry(p.x, p.y) || b.slope(p.x, p.y) > 0.35 || !b.off_roads(net, p, 1.5) {
            continue;
        }
        let yaw = yaw_along(d) + (turn - 0.5) * 0.8;
        b.put(&wp.wreck, p.x, p.y, None, yaw);
        b.clear(p, 3.5);
    }
}

/// Wooden fence runs along roads through the plains.
fn fences(b: &mut Builder, net: &RoadNetwork, walk: &Walk, fp: &FenceParams, r: &mut impl Rng) {
    let len = walk.length();
    let expect = fp.per_km * len / 1000.0;
    let n = expect.floor() as u32 + u32::from(unit01(r) < expect.fract());
    for _ in 0..n {
        let (u, side, run) = (unit01(r), unit01(r), unit01(r));
        let run = fp.run_min_m + run * (fp.run_max_m - fp.run_min_m);
        let s0 = 40.0 + u * (len - 80.0 - run).max(0.0);
        let side = if side < 0.5 { 1.0 } else { -1.0 };
        let mut s = s0;
        while s < s0 + run && s < len - 40.0 {
            let (c, _, d, tunnel) = walk.sample(s + fp.segment_m * 0.5);
            let p = c + left(d) * side * fp.offset_m;
            let col = b.g.column(p.x, p.y);
            let ok = !tunnel
                && col.biome == Biome::Plains
                && !matches!(
                    col.surface,
                    Material::Asphalt | Material::Sand | Material::Mud
                )
                && b.dry(p.x, p.y)
                && b.slope(p.x, p.y) < 0.4
                && b.off_roads(net, p, 2.0);
            if ok && b.put(&fp.fence, p.x, p.y, None, yaw_along(d)) {
                b.clear(p, 2.5);
            }
            s += fp.segment_m;
        }
    }
}

/// An outpost at each seeded point of interest: a shack and a lookout tower
/// beyond the road's end, chain-link fence behind them and barriers across
/// the road end.
fn outposts(b: &mut Builder, net: &RoadNetwork, p: &RoadsideParams) {
    let op = &p.outposts;
    for (i, poi) in net.pois.iter().enumerate().skip(2) {
        // The direction the road arrives in.
        let Some(dir) = net.roads.iter().find_map(|road| {
            let pts = &road.points;
            if pts.len() < 3 {
                return None;
            }
            if road.to == i {
                Some((pts[pts.len() - 1].pos - pts[pts.len() - 3].pos).normalize_or(Vec2::X))
            } else if road.from == i {
                Some((pts[0].pos - pts[2].pos).normalize_or(Vec2::X))
            } else {
                None
            }
        }) else {
            continue;
        };
        let l = left(dir);
        let mut r = rng::stream(b.g.seed ^ (i as u64) << 40, ROADSIDE_STREAM ^ 0x0071);
        let flip = if unit01(&mut r) < 0.5 { 1.0 } else { -1.0 };
        let l = l * flip;
        // A dead end gets barriers across it; a junction keeps its roads
        // open.
        let roads_here = net
            .roads
            .iter()
            .filter(|r| r.from == i || r.to == i)
            .count();
        b.clear(*poi + dir * 6.0, op.clear_m);
        // The shack on one side of the road's end, the tower on the other,
        // each moved to the other side if a road runs there.
        let spot = |b: &Builder, at: &dyn Fn(f32) -> Vec2, margin: f32| {
            [1.0f32, -1.0]
                .into_iter()
                .map(at)
                .find(|p| b.dry(p.x, p.y) && b.off_roads(net, *p, margin))
        };
        if let Some(c) = spot(b, &|side| *poi + dir * 10.0 + l * 12.0 * side, 4.0) {
            b.put(&op.shack, c.x, c.y, None, yaw_along(dir));
        }
        if let Some(c) = spot(b, &|side| *poi + dir * 6.0 - l * 13.0 * side, 2.5) {
            b.put(&op.tower, c.x, c.y, None, yaw_along(dir));
        }
        // Chain-link behind: three 10 m panels in a line across the end.
        for k in -1i32..=1 {
            let c = *poi + dir * 22.0 + l * (k as f32 * 10.0);
            if b.dry(c.x, c.y) && b.off_roads(net, c, 1.0) {
                b.put(&op.chain, c.x, c.y, None, yaw_along(l));
            }
        }
        if roads_here == 1 {
            // Just beyond the asphalt and shoulder at the road's end.
            let past = net.params.width_m * 0.5 + net.params.shoulder_m + 1.6;
            for k in [-1.5f32, 1.5] {
                let c = *poi + dir * past + l * k;
                b.put(&op.barrier, c.x, c.y, None, yaw_along(l));
            }
        }
    }
}

/// A whole number from `min..=max` by a draw.
fn count(r: &mut impl Rng, min: u32, max: u32) -> u32 {
    min + ((unit01(r) * (max - min + 1) as f32) as u32).min(max - min)
}

/// How many of `per_km` along a road of `len` m: the whole part, and one
/// more by a draw for the fraction.
fn per_road(r: &mut impl Rng, per_km: f32, len: f32) -> u32 {
    let expect = per_km * len / 1000.0;
    expect.floor() as u32 + u32::from(unit01(r) < expect.fract())
}

/// Abandoned camps a little way off the road: a fire pit, a tarp shelter
/// beside it and a few extras about them, cleared of trees.
fn camps(b: &mut Builder, net: &RoadNetwork, walk: &Walk, cp: &CampParams, r: &mut impl Rng) {
    let len = walk.length();
    for _ in 0..per_road(r, cp.per_km, len) {
        // Every camp draws the same values, kept or not.
        let (u, side, off, turn) = (unit01(r), unit01(r), unit01(r), unit01(r));
        let n = count(r, cp.extras_min, cp.extras_max);
        let mut extras = [(0.0f32, 0.0f32, 0.0f32, 0usize); 8];
        for e in &mut extras {
            *e = (
                unit01(r),
                unit01(r),
                unit01(r),
                (unit01(r) * cp.extras.len() as f32) as usize,
            );
        }
        let s = 60.0 + u * (len - 120.0).max(0.0);
        let (c, _, d, tunnel) = walk.sample(s);
        let side = if side < 0.5 { 1.0 } else { -1.0 };
        let fire =
            c + left(d) * side * (cp.offset_min_m + off * (cp.offset_max_m - cp.offset_min_m));
        if tunnel || !b.free(net, fire, cp.max_slope) {
            continue;
        }
        let yaw = turn * std::f32::consts::TAU;
        b.put(&cp.fire, fire.x, fire.y, None, yaw);
        // The shelter on the far side of the fire from the road, its open
        // side (+Z) to the fire.
        let away = left(d) * side;
        let tarp = fire + away * cp.radius_m;
        if b.free(net, tarp, cp.max_slope) {
            b.put(&cp.tarp, tarp.x, tarp.y, None, yaw_along(left(away)));
        }
        for &(a, rr, t, k) in extras.iter().take(n as usize) {
            let ang = a * std::f32::consts::TAU;
            let at =
                fire + Vec2::new(libm::cosf(ang), libm::sinf(ang)) * cp.radius_m * (0.7 + 0.6 * rr);
            if let Some(id) = cp.extras.get(k.min(cp.extras.len().saturating_sub(1)))
                && b.free(net, at, cp.max_slope)
                && (at - tarp).length() > 2.5
            {
                b.put(id, at.x, at.y, None, t * std::f32::consts::TAU);
            }
        }
        b.clear(fire, cp.clear_m);
    }
}

/// Stray items in small groups along the road, thinned by biome.
fn strays(b: &mut Builder, net: &RoadNetwork, walk: &Walk, items: &[StrayItem], r: &mut impl Rng) {
    let len = walk.length();
    for it in items {
        for _ in 0..per_road(r, it.per_km, len) {
            // Every group draws the same values, kept or not.
            let (u, side, off, keep) = (unit01(r), unit01(r), unit01(r), unit01(r));
            let n = count(r, it.count_min, it.count_max);
            let mut spots = [(0.0f32, 0.0f32, 0.0f32); 6];
            for p in &mut spots {
                *p = (unit01(r), unit01(r), unit01(r));
            }
            let s = 30.0 + u * (len - 60.0).max(0.0);
            let (c, _, d, tunnel) = walk.sample(s);
            let side = if side < 0.5 { 1.0 } else { -1.0 };
            let centre =
                c + left(d) * side * (it.offset_min_m + off * (it.offset_max_m - it.offset_min_m));
            if tunnel || keep >= b.biome_weight(it, centre.x, centre.y) {
                continue;
            }
            for (k, &(a, rr, t)) in spots.iter().take(n as usize).enumerate() {
                let at = if k == 0 {
                    centre
                } else {
                    let ang = a * std::f32::consts::TAU;
                    centre + Vec2::new(libm::cosf(ang), libm::sinf(ang)) * it.spread_m * rr
                };
                if !b.free(net, at, it.max_slope) {
                    continue;
                }
                let yaw = if it.face_road {
                    // +Z (the model's face) towards the road, a little off:
                    // +Z is the left of +X.
                    yaw_along(-d * side) + (t - 0.5) * 0.5
                } else {
                    t * std::f32::consts::TAU
                };
                if b.put(&it.species, at.x, at.y, None, yaw) {
                    b.clear(at, 1.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_data_matches_the_file() {
        assert_eq!(&generated(), RoadsideParams::builtin());
    }

    #[test]
    fn mission_worlds_have_no_roadside_props() {
        assert!(layout(&Generator::new(1)).is_empty());
    }

    #[test]
    fn the_layout_is_pure_and_has_every_kind() {
        let g = Generator::open_world(26);
        let a = build(&g, RoadsideParams::builtin(), FoliageParams::builtin());
        let b = build(&g, RoadsideParams::builtin(), FoliageParams::builtin());
        assert_eq!(a.cells, b.cells);
        assert_eq!(a.lines, b.lines);
        let fp = FoliageParams::builtin();
        let p = RoadsideParams::builtin();
        for id in [
            &p.power.pylon,
            &p.rails.rail,
            &p.signs.sign,
            &p.wrecks.wreck,
            &p.outposts.shack,
            &p.outposts.tower,
        ] {
            let si = fp
                .species
                .iter()
                .position(|s| &s.id == id)
                .expect("a species") as u16;
            assert!(a.counts.get(&si).copied().unwrap_or(0) > 0, "no {id}");
        }
        assert!(!a.lines.is_empty());
    }
}
