//! The navmesh: tiles, and the links between them. Follows the shape of
//! Detour's `dtNavMesh` (see [`super`] for the credit).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use fate_core::math::I64Vec3;
use fate_core::{CHUNK_SIZE, Vec3};

use super::{CELLS, NO_LINK, NavPoly, NavTile, PORTAL, TileCoord, Y_PER_M};
use crate::voxel::VOXEL;

/// A polygon of a [`NavMesh`]. It goes stale when its tile is replaced or
/// removed: [`NavMesh::is_valid`] then says no, and queries refuse it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PolyRef {
    /// The tile's slot.
    pub slot: u16,
    /// How often the slot had been filled.
    pub salt: u16,
    /// The polygon in the tile.
    pub poly: u16,
}

/// A way across a tile side.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Link {
    poly: u16,
    edge: u8,
    /// The shared stretch, in cells along the side.
    lo: u8,
    hi: u8,
    to: PolyRef,
}

#[derive(Clone, Debug, Default)]
struct Slot {
    salt: u16,
    tile: Option<Arc<NavTile>>,
    /// The tile's origin in the mesh's frame, m.
    offset: Vec3,
    /// Sorted, so a polygon's links are together.
    links: Vec<Link>,
    /// Each polygon's bounds, m from the tile's origin.
    bounds: Vec<(Vec3, Vec3)>,
    /// Which doors, by [`NavPoly::area`], are shut; empty if none is.
    shut: Vec<bool>,
}

/// A step from a polygon to its neighbour, with the edge between them.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Portal {
    /// The neighbour.
    pub to: PolyRef,
    /// The edge's left end, seen when crossing it.
    pub left: Vec3,
    /// Its right end.
    pub right: Vec3,
}

/// The tiles around the players, linked. Positions are metres from
/// [`NavMesh::set_origin`]'s chunk, the sim's floating origin.
#[derive(Clone, Debug, Default)]
pub struct NavMesh {
    slots: Vec<Slot>,
    by_coord: BTreeMap<TileCoord, u16>,
    free: Vec<u16>,
    origin: I64Vec3,
    /// The doors that are shut.
    shut: BTreeSet<u64>,
}

impl Slot {
    fn set_shut(&mut self, shut: &BTreeSet<u64>) {
        self.shut.clear();
        if let Some(t) = &self.tile
            && t.doors.iter().any(|d| shut.contains(d))
        {
            self.shut.push(false);
            self.shut.extend(t.doors.iter().map(|d| shut.contains(d)));
        }
    }

    fn is_shut(&self, poly: u16) -> bool {
        !self.shut.is_empty()
            && self
                .tile
                .as_ref()
                .and_then(|t| t.polys.get(poly as usize))
                .is_some_and(|p| self.shut[p.area as usize])
    }
}

impl NavMesh {
    /// An empty mesh at the world's origin.
    pub fn new() -> Self {
        Self::default()
    }

    /// Moves the frame that positions are given in, after the sim's floating
    /// origin shifts to chunk `origin`.
    pub fn set_origin(&mut self, origin: I64Vec3) {
        if self.origin != origin {
            self.origin = origin;
            for s in &mut self.slots {
                if let Some(t) = &s.tile {
                    s.offset = (t.origin().chunk - origin).as_vec3() * CHUNK_SIZE;
                }
            }
        }
    }

    /// The tiles in it, in coordinate order.
    pub fn tiles(&self) -> impl Iterator<Item = &Arc<NavTile>> {
        self.by_coord
            .values()
            .filter_map(|&s| self.slots[s as usize].tile.as_ref())
    }

    /// The tile at `c`.
    pub fn tile(&self, c: TileCoord) -> Option<&Arc<NavTile>> {
        self.slots[*self.by_coord.get(&c)? as usize].tile.as_ref()
    }

    /// Adds or replaces a tile and links it to its neighbours. References
    /// into the tile it replaces go stale.
    pub fn insert(&mut self, tile: Arc<NavTile>) {
        let c = tile.coord;
        self.remove(c);
        let i = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot::default());
            (self.slots.len() - 1) as u16
        });
        let s = &mut self.slots[i as usize];
        s.salt = s.salt.wrapping_add(1);
        s.offset = (tile.origin().chunk - self.origin).as_vec3() * CHUNK_SIZE;
        s.bounds = tile
            .detail
            .iter()
            .enumerate()
            .map(|(k, d)| {
                let end = tile
                    .detail
                    .get(k + 1)
                    .map_or(tile.detail_verts.len(), |n| n.vert as usize);
                tile.detail_verts[d.vert as usize..end]
                    .iter()
                    .fold((Vec3::MAX, Vec3::MIN), |(lo, hi), v| {
                        (lo.min(Vec3::from(*v)), hi.max(Vec3::from(*v)))
                    })
            })
            .collect();
        s.tile = Some(tile);
        s.set_shut(&self.shut);
        self.by_coord.insert(c, i);
        self.relink_around(c);
    }

    /// Drops the tile at `c`.
    pub fn remove(&mut self, c: TileCoord) -> bool {
        let Some(i) = self.by_coord.remove(&c) else {
            return false;
        };
        let s = &mut self.slots[i as usize];
        s.tile = None;
        s.links.clear();
        s.bounds.clear();
        s.shut.clear();
        self.free.push(i);
        self.relink_around(c);
        true
    }

    /// Shuts or opens door `id`: no path leads into a shut one. Costs no
    /// rebuild. Doors nobody has shut are open.
    pub fn set_door(&mut self, id: u64, open: bool) {
        let changed = if open {
            self.shut.remove(&id)
        } else {
            self.shut.insert(id)
        };
        if changed {
            for s in &mut self.slots {
                if s.tile.as_ref().is_some_and(|t| t.doors.contains(&id)) {
                    s.set_shut(&self.shut);
                }
            }
        }
    }

    /// Does `r` name a polygon that can be walked into: one that is not
    /// stale and not in a shut door?
    pub fn is_open(&self, r: PolyRef) -> bool {
        self.is_valid(r) && !self.is_shut(r)
    }

    fn is_shut(&self, r: PolyRef) -> bool {
        self.slots[r.slot as usize].is_shut(r.poly)
    }

    fn relink_around(&mut self, c: TileCoord) {
        for (dx, dz) in [(0, 0), (-1, 0), (0, 1), (1, 0), (0, -1)] {
            if let Some(&i) = self.by_coord.get(&TileCoord::new(c.x + dx, c.z + dz)) {
                self.slots[i as usize].links = self.links_of(i);
            }
        }
    }

    /// The links from slot `i` to its loaded neighbours.
    fn links_of(&self, i: u16) -> Vec<Link> {
        let mut out = Vec::new();
        let Some(t) = &self.slots[i as usize].tile else {
            return out;
        };
        for (side, (dx, dz)) in super::field::DIRS.into_iter().enumerate() {
            let n = TileCoord::new(t.coord.x + dx as i64, t.coord.z + dz as i64);
            let Some(&j) = self.by_coord.get(&n) else {
                continue;
            };
            let ns = &self.slots[j as usize];
            let Some(nt) = &ns.tile else { continue };
            // Their heights in ours, 1/16 m.
            let lift = (nt.base - t.base) as f32 * CHUNK_SIZE * Y_PER_M;
            let climb = super::config().max_climb_m * Y_PER_M;
            let theirs = side_edges(nt, (side as u16 + 2) % 4);
            for a in side_edges(t, side as u16) {
                for b in &theirs {
                    let (lo, hi) = (a.lo.max(b.lo), a.hi.min(b.hi));
                    if lo >= hi {
                        continue;
                    }
                    // Either end of the shared stretch within a step.
                    let near = |s: f32| (a.at(s) - b.at(s) - lift).abs() <= climb;
                    if near(lo as f32) || near(hi as f32) {
                        out.push(Link {
                            poly: a.poly,
                            edge: a.edge,
                            lo: lo as u8,
                            hi: hi as u8,
                            to: PolyRef {
                                slot: j,
                                salt: ns.salt,
                                poly: b.poly,
                            },
                        });
                    }
                }
            }
        }
        out.sort_unstable();
        out
    }

    /// Does `r` still name a polygon?
    pub fn is_valid(&self, r: PolyRef) -> bool {
        self.get(r).is_some()
    }

    pub(super) fn get(&self, r: PolyRef) -> Option<(&NavTile, &NavPoly, Vec3)> {
        let s = self.slots.get(r.slot as usize)?;
        let t = s.tile.as_deref()?;
        (s.salt == r.salt).then_some(())?;
        Some((t, t.polys.get(r.poly as usize)?, s.offset))
    }

    /// Calls `f` for every polygon next to `r` that can be walked into, in
    /// edge order.
    pub fn neighbours(&self, r: PolyRef, mut f: impl FnMut(Portal)) {
        let Some((t, p, o)) = self.get(r) else { return };
        for (e, &l) in p.links().iter().enumerate() {
            if l == NO_LINK {
                continue;
            }
            let (a, b) = self.edge(t, p, o, e);
            if l & PORTAL == 0 {
                let to = PolyRef { poly: l, ..r };
                if self.is_shut(to) {
                    continue;
                }
                f(Portal {
                    to,
                    left: b,
                    right: a,
                });
                continue;
            }
            for k in self.links(r, e).iter().filter(|k| !self.is_shut(k.to)) {
                let (right, left) = clip(a, b, o, l, k);
                f(Portal {
                    to: k.to,
                    left,
                    right,
                });
            }
        }
    }

    fn links(&self, r: PolyRef, e: usize) -> &[Link] {
        let l = &self.slots[r.slot as usize].links;
        let from = l.partition_point(|k| (k.poly, k.edge as usize) < (r.poly, e));
        let to = l.partition_point(|k| (k.poly, k.edge as usize) <= (r.poly, e));
        &l[from..to]
    }

    fn edge(&self, t: &NavTile, p: &NavPoly, o: Vec3, e: usize) -> (Vec3, Vec3) {
        let v = p.verts();
        (o + t.vert(v[e]), o + t.vert(v[(e + 1) % v.len()]))
    }

    /// The step from `a` to its neighbour `b`.
    pub fn portal(&self, a: PolyRef, b: PolyRef) -> Option<Portal> {
        let mut out = None;
        self.neighbours(a, |p| {
            if p.to == b && out.is_none() {
                out = Some(p);
            }
        });
        out
    }

    /// The corners of polygon `r` (none if stale).
    pub fn corners(&self, r: PolyRef) -> impl Iterator<Item = Vec3> + '_ {
        self.get(r)
            .into_iter()
            .flat_map(|(t, p, o)| p.verts().iter().map(move |&i| o + t.vert(i)))
    }

    /// Calls `f` for every wall stretch of polygon `r`: `(from, to)`. A shut
    /// door is a wall.
    pub fn walls(&self, r: PolyRef, mut f: impl FnMut(Vec3, Vec3)) {
        let Some((t, p, o)) = self.get(r) else { return };
        for (e, &l) in p.links().iter().enumerate() {
            let (a, b) = self.edge(t, p, o, e);
            if l == NO_LINK || (l & PORTAL == 0 && self.is_shut(PolyRef { poly: l, ..r })) {
                f(a, b);
            } else if l & PORTAL != 0 {
                // What no neighbour covers.
                let along = |q: Vec3| if l & 1 == 0 { q.z - o.z } else { q.x - o.x };
                let (s0, s1) = (along(a) / VOXEL, along(b) / VOXEL);
                let up = s0 < s1;
                let at = |s: f32| a + (b - a) * ((s - s0) / (s1 - s0));
                let mut open: Vec<(f32, f32)> = self
                    .links(r, e)
                    .iter()
                    .filter(|k| !self.is_shut(k.to))
                    .map(|k| (k.lo as f32, k.hi as f32))
                    .collect();
                open.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut from = s0.min(s1);
                open.push((s0.max(s1), s0.max(s1)));
                for (lo, hi) in open {
                    if lo > from {
                        if up {
                            f(at(from), at(lo));
                        } else {
                            f(at(lo), at(from));
                        }
                    }
                    from = from.max(hi);
                }
            }
        }
    }

    /// The polygons whose bounds touch the box `lo..hi`, in a fixed order.
    pub fn overlapping(&self, lo: Vec3, hi: Vec3, mut f: impl FnMut(PolyRef)) {
        let tile = |v: f32, o: i64| libm::floorf(v / CHUNK_SIZE) as i64 + o;
        for x in tile(lo.x, self.origin.x)..=tile(hi.x, self.origin.x) {
            for z in tile(lo.z, self.origin.z)..=tile(hi.z, self.origin.z) {
                let Some(&i) = self.by_coord.get(&TileCoord::new(x, z)) else {
                    continue;
                };
                let s = &self.slots[i as usize];
                let (l, h) = (lo - s.offset, hi - s.offset);
                for (k, (a, b)) in s.bounds.iter().enumerate() {
                    if a.cmple(h).all() && b.cmpge(l).all() {
                        f(PolyRef {
                            slot: i,
                            salt: s.salt,
                            poly: k as u16,
                        });
                    }
                }
            }
        }
    }
}

/// Cuts edge `a b` down to link `k`'s stretch of tile side `l`.
fn clip(a: Vec3, b: Vec3, o: Vec3, l: u16, k: &Link) -> (Vec3, Vec3) {
    let along = |q: Vec3| if l & 1 == 0 { q.z - o.z } else { q.x - o.x };
    let (s0, s1) = (along(a), along(b));
    let at = |s: f32| a + (b - a) * ((s * VOXEL - s0) / (s1 - s0));
    let (p, q) = (at(k.lo as f32), at(k.hi as f32));
    if s0 < s1 { (p, q) } else { (q, p) }
}

/// A polygon edge on a tile side.
struct SideEdge {
    poly: u16,
    edge: u8,
    /// Cells along the side.
    lo: u16,
    hi: u16,
    y_lo: f32,
    y_hi: f32,
}

impl SideEdge {
    fn at(&self, s: f32) -> f32 {
        let t = (s - self.lo as f32) / (self.hi - self.lo) as f32;
        self.y_lo + (self.y_hi - self.y_lo) * t
    }
}

fn side_edges(t: &NavTile, side: u16) -> Vec<SideEdge> {
    let along = if side.is_multiple_of(2) { 2 } else { 0 };
    let mut out = Vec::new();
    for (i, p) in t.polys.iter().enumerate() {
        let v = p.verts();
        for (e, &l) in p.links().iter().enumerate() {
            if l != PORTAL | side {
                continue;
            }
            let mut a = t.verts[v[e] as usize];
            let mut b = t.verts[v[(e + 1) % v.len()] as usize];
            if a[along] > b[along] {
                std::mem::swap(&mut a, &mut b);
            }
            debug_assert!(b[along] <= CELLS as u16);
            if a[along] < b[along] {
                out.push(SideEdge {
                    poly: i as u16,
                    edge: e as u8,
                    lo: a[along],
                    hi: b[along],
                    y_lo: a[1] as f32,
                    y_hi: b[1] as f32,
                });
            }
        }
    }
    out
}
