//! The crowd: many agents walking the navmesh without running into each
//! other. Follows the shape of Detour's `dtCrowd`.
//!
//! Each agent keeps a *corridor*, the polygons between it and its target.
//! Every tick it steers to the corridor's next corner, picks the velocity
//! nearest to that which avoids its neighbours and the walls, is pushed out
//! of whoever it still overlaps, and slides along the mesh.
//!
//! Deterministic: agents update in id order from the state at the start of
//! each phase, candidate velocities come from a table, and every loop is
//! bounded.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use fate_core::Vec3;
use serde::Deserialize;

use super::mesh::{NavMesh, PolyRef};
use super::query::{NavPoint, NavQuery, move_along, raycast_path, straight_path};

/// Crowd settings, from `data/nav.ron`.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrowdConfig {
    /// Path searches per tick; the rest wait their turn.
    pub paths_per_tick: u32,
    /// Polygons a search may look at.
    pub path_nodes: u32,
    /// A target that moved this far from the path's end needs a new path, m.
    pub repath_m: f32,
    /// Ticks between an agent's searches at least.
    pub repath_ticks: u32,
    /// Ticks between an agent's tries at a straighter corridor.
    pub optimise_ticks: u32,
    /// Neighbours an agent avoids at most.
    pub neighbours: u32,
    /// How far ahead collisions count, s.
    pub horizon_s: f32,
    /// Weight of straying from the wanted velocity.
    pub w_want: f32,
    /// Weight of changing velocity.
    pub w_keep: f32,
    /// Weight of hitting something soon.
    pub w_hit: f32,
    /// Agents closer than their radii plus this push apart, m.
    pub gap_m: f32,
    /// The push at contact, m/s.
    pub push_mps: f32,
}

/// An agent's size and speed.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AgentParams {
    /// Its radius, m.
    pub radius_m: f32,
    /// Top speed, m/s.
    pub speed_mps: f32,
    /// Largest change of velocity, m/s².
    pub accel_mps2: f32,
}

/// What an agent wants.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub enum Goal {
    /// Stand still.
    #[default]
    Stay,
    /// Walk to a point.
    Go(Vec3),
    /// Move at a velocity, staying on the mesh and out of others' way.
    Drift(Vec3),
}

/// One walker.
#[derive(Clone, Debug)]
pub struct Agent {
    /// Size and speed.
    pub params: AgentParams,
    /// What it wants.
    pub goal: Goal,
    /// Where it stands, on the mesh.
    pub at: NavPoint,
    /// Its velocity, m/s.
    pub vel: Vec3,
    /// The polygons to its target; the first is the one it stands on.
    corridor: Vec<PolyRef>,
    /// Where the corridor leads.
    end: Vec3,
    /// The corridor reaches the target.
    whole: bool,
    /// Ticks until it may search again.
    wait: u32,
    queued: bool,
    /// Shoved out of its corridor, which now starts with the way back in.
    strayed: bool,
    /// The way back in is a detour: search again.
    detour: bool,
    /// Where it is headed, before anyone pushes it.
    dir: Vec3,
    want: Vec3,
    next: Vec3,
}

impl Agent {
    /// True if it has a path all the way to its target.
    pub fn has_path(&self) -> bool {
        self.whole && !self.corridor.is_empty()
    }
}

/// The 16 headings candidates try: cos and sin of k × 22.5°.
const C1: f32 = 0.923_879_5;
const C2: f32 = 0.707_106_77;
const C3: f32 = 0.382_683_43;
const HEADINGS: [(f32, f32); 16] = [
    (1.0, 0.0),
    (C1, C3),
    (C2, C2),
    (C3, C1),
    (0.0, 1.0),
    (-C3, C1),
    (-C2, C2),
    (-C1, C3),
    (-1.0, 0.0),
    (-C1, -C3),
    (-C2, -C2),
    (-C3, -C1),
    (0.0, -1.0),
    (C3, -C1),
    (C2, -C2),
    (C1, -C3),
];

/// How far down its corridor an agent looks for corners.
const LOOK_POLYS: usize = 12;
/// How far an agent looks for neighbours to avoid, m.
const SIGHT_M: f32 = 7.0;
/// Side of the neighbour grid's cells, m.
const GRID_M: f32 = 4.0;
/// Where avoidance looks first, m: in a crowd the nearest few are all here.
const CLOSE_M: f32 = 3.3;
/// Side of the cells it looks through, m.
const CLOSE_GRID_M: f32 = 2.0;
/// Rounds of pushing overlapping agents apart.
const PUSH_ROUNDS: u32 = 3;

/// The agents, by the owner's ids.
#[derive(Debug)]
pub struct Crowd {
    /// Settings.
    pub cfg: CrowdConfig,
    agents: BTreeMap<u32, Agent>,
    queue: VecDeque<u32>,
    query: NavQuery,
    now: u32,
}

/// What avoidance needs to know of an agent.
#[derive(Copy, Clone)]
struct Body {
    pos: Vec3,
    vel: Vec3,
    radius: f32,
}

/// A neighbour as avoidance scores it.
struct Other {
    /// The way to it.
    d: Vec3,
    /// That squared, less both radii squared: under 0 is overlapping.
    c: f32,
    vel: Vec3,
    walks: bool,
}

/// Agents by grid cell, sorted.
struct Grid {
    /// Side of a cell, m.
    side: f32,
    cells: Vec<((i32, i32), u32)>,
    /// Where each entry of `cells` stands, x and z.
    at: Vec<(f32, f32)>,
}

impl Grid {
    fn cell(p: Vec3, side: f32) -> (i32, i32) {
        (
            libm::floorf(p.x / side) as i32,
            libm::floorf(p.z / side) as i32,
        )
    }

    fn new(b: &[Body], side: f32) -> Self {
        let mut grid = Self {
            side,
            cells: (0..b.len() as u32).map(|i| ((0, 0), i)).collect(),
            at: Vec::with_capacity(b.len()),
        };
        grid.refresh(b);
        grid
    }

    /// Sorts the same agents again after they moved: quick if most stayed in
    /// their cells.
    fn refresh(&mut self, b: &[Body]) {
        for (cell, i) in &mut self.cells {
            *cell = Self::cell(b[*i as usize].pos, self.side);
        }
        self.cells.sort_unstable();
        self.at.clear();
        self.at.extend(self.cells.iter().map(|&(_, i)| {
            let p = b[i as usize].pos;
            (p.x, p.z)
        }));
    }

    /// Calls `f` with every agent in the cells within `r` of `p` that is
    /// closer than `most` along the ground, and the square of how far it is.
    fn near(&self, p: Vec3, r: f32, most: f32, mut f: impl FnMut(usize, f32)) {
        let most = most * most;
        let (lo, hi) = (
            Self::cell(p - Vec3::splat(r), self.side),
            Self::cell(p + Vec3::splat(r), self.side),
        );
        for x in lo.0..=hi.0 {
            let from = self.cells.partition_point(|e| e.0 < (x, lo.1));
            let row = &self.cells[from..];
            let n = row.partition_point(|e| e.0 <= (x, hi.1));
            for (e, at) in row[..n].iter().zip(&self.at[from..]) {
                let (dx, dz) = (at.0 - p.x, at.1 - p.z);
                let d = dx * dx + dz * dz;
                if d < most {
                    f(e.1 as usize, d);
                }
            }
        }
    }
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

impl Crowd {
    /// An empty crowd.
    pub fn new(cfg: CrowdConfig) -> Self {
        Self {
            cfg,
            agents: BTreeMap::new(),
            queue: VecDeque::new(),
            query: NavQuery::new(),
            now: 0,
        }
    }

    /// Puts agent `id` on the mesh near `pos`. False if there is no mesh
    /// there.
    pub fn add(&mut self, mesh: &NavMesh, id: u32, pos: Vec3, params: AgentParams) -> bool {
        let Some(at) = mesh.nearest(pos, Vec3::new(2.0, 4.0, 2.0)) else {
            return false;
        };
        self.agents.insert(
            id,
            Agent {
                params,
                goal: Goal::Stay,
                at,
                vel: Vec3::ZERO,
                corridor: vec![at.poly],
                end: at.pos,
                whole: false,
                wait: 0,
                queued: false,
                strayed: false,
                detour: false,
                dir: Vec3::ZERO,
                want: Vec3::ZERO,
                next: Vec3::ZERO,
            },
        );
        true
    }

    /// Takes agent `id` out.
    pub fn remove(&mut self, id: u32) {
        self.agents.remove(&id);
    }

    /// Agent `id`.
    pub fn get(&self, id: u32) -> Option<&Agent> {
        self.agents.get(&id)
    }

    /// Agent `id`, to set its goal or parameters.
    pub fn get_mut(&mut self, id: u32) -> Option<&mut Agent> {
        self.agents.get_mut(&id)
    }

    /// The agents in id order.
    pub fn agents(&self) -> impl Iterator<Item = (u32, &Agent)> {
        self.agents.iter().map(|(i, a)| (*i, a))
    }

    /// Moves every position by `by`, after the floating origin shifts.
    pub fn shift(&mut self, by: Vec3) {
        for a in self.agents.values_mut() {
            a.at.pos += by;
            a.end += by;
            if let Goal::Go(p) = &mut a.goal {
                *p += by;
            }
        }
    }

    /// Moves everyone by one tick of `dt` seconds. Returns the agents that
    /// lost the mesh under them (their tile unloaded); they stay put.
    pub fn update(&mut self, mesh: &NavMesh, dt: f32) -> Vec<u32> {
        self.now = self.now.wrapping_add(1);
        let lost = self.recover(mesh);
        self.plan(mesh);
        let ids: Vec<u32> = self.agents.keys().copied().collect();
        self.steer(mesh, &ids);
        self.avoid(mesh, &ids, dt);
        self.advance(mesh, &ids, dt);
        lost
    }

    /// Puts agents whose polygon went stale back on the mesh.
    fn recover(&mut self, mesh: &NavMesh) -> Vec<u32> {
        let mut lost = Vec::new();
        for (id, a) in &mut self.agents {
            if !mesh.is_valid(a.at.poly) {
                match mesh.nearest(a.at.pos, Vec3::new(2.0, 4.0, 2.0)) {
                    Some(at) => a.at = at,
                    None => {
                        lost.push(*id);
                        a.vel = Vec3::ZERO;
                        continue;
                    }
                }
                a.corridor = vec![a.at.poly];
                a.whole = false;
                a.wait = 0;
            }
            // A tile rebuilt or a door shut farther along: walk what is left of the path,
            // and search again at once.
            if let Some(k) = (1..a.corridor.len()).find(|&k| !mesh.is_open(a.corridor[k])) {
                a.corridor.truncate(k);
                a.whole = false;
                a.wait = 0;
            }
        }
        lost
    }

    /// Queues the agents that need a path and serves the first few.
    fn plan(&mut self, mesh: &NavMesh) {
        let far = self.cfg.repath_m * self.cfg.repath_m;
        for (id, a) in &mut self.agents {
            a.wait = a.wait.saturating_sub(1);
            let Goal::Go(to) = a.goal else { continue };
            let stale = !a.whole || a.detour || flat(to - a.end).length_squared() > far;
            if stale && a.wait == 0 && !a.queued && mesh.is_valid(a.at.poly) {
                a.queued = true;
                self.queue.push_back(*id);
            }
        }
        let mut left = self.cfg.paths_per_tick;
        while left > 0 {
            let Some(id) = self.queue.pop_front() else {
                break;
            };
            let Some(a) = self.agents.get_mut(&id) else {
                continue;
            };
            a.queued = false;
            (a.strayed, a.detour) = (false, false);
            let Goal::Go(to) = a.goal else { continue };
            if !mesh.is_valid(a.at.poly) {
                continue;
            }
            left -= 1;
            // Agents spread their next searches out by id.
            a.wait = self.cfg.repath_ticks + id % 4;
            let Some(goal) = mesh.nearest(to, Vec3::new(4.0, 6.0, 4.0)) else {
                continue;
            };
            let nodes = self.cfg.path_nodes as usize;
            if let Some(p) = self.query.find_path(mesh, a.at, goal, nodes) {
                a.whole = p.complete;
                a.end = if p.complete {
                    goal.pos
                } else {
                    p.polys
                        .last()
                        .and_then(|r| mesh.closest(*r, goal.pos))
                        .unwrap_or(a.at.pos)
                };
                a.corridor = p.polys;
            }
        }
    }

    /// Sets each agent's wanted velocity: to its next corner, plus a push
    /// from whoever crowds it.
    fn steer(&mut self, mesh: &NavMesh, ids: &[u32]) {
        let bodies = self.bodies();
        let grid = Grid::new(&bodies, GRID_M);
        let (now, cfg) = (self.now, self.cfg);
        let mut corners = Vec::new();
        let mut seen = Vec::new();
        for (i, a) in self.agents.values_mut().enumerate() {
            let top = a.params.speed_mps;
            let mut want = match a.goal {
                Goal::Stay => Vec3::ZERO,
                Goal::Drift(v) => flat(v).clamp_length_max(top),
                Goal::Go(to) => {
                    // A target moving inside the last polygon moves the end.
                    if a.whole
                        && let Some(&last) = a.corridor.last()
                        && mesh.is_over(last, to)
                    {
                        a.end = to;
                    }
                    let look = a.corridor.len().min(LOOK_POLYS);
                    straight_path(mesh, a.at.pos, a.end, &a.corridor[..look], 3, &mut corners);
                    // Every so often, cut straight to the farthest corner in
                    // sight.
                    if (now.wrapping_add(ids[i])).is_multiple_of(cfg.optimise_ticks.max(1))
                        && corners.len() > 1
                    {
                        let to = corners[1].pos;
                        seen.clear();
                        if raycast_path(mesh, a.at, to, &mut seen).is_some_and(|h| h.t >= 1.0)
                            && shortcut(&mut a.corridor, &seen)
                        {
                            a.strayed = false;
                            let look = a.corridor.len().min(LOOK_POLYS);
                            straight_path(
                                mesh,
                                a.at.pos,
                                a.end,
                                &a.corridor[..look],
                                3,
                                &mut corners,
                            );
                        }
                        // No way to cut the detour back into the corridor.
                        a.detour |= a.strayed;
                    }
                    along(a, &corners, top)
                }
            };
            let me = bodies[i];
            let mut push = Vec3::ZERO;
            grid.near(me.pos, 2.0 * me.radius + cfg.gap_m, f32::MAX, |j, _| {
                let o = bodies[j];
                let reach = me.radius + o.radius + cfg.gap_m;
                let d = flat(me.pos - o.pos);
                let dist = d.length();
                if j != i && dist < reach && (me.pos.y - o.pos.y).abs() < 2.0 {
                    let away = if dist > 1e-4 {
                        d / dist
                    } else {
                        // Exactly on top of each other: part by id.
                        let (c, s) = HEADINGS[ids[i] as usize % 16];
                        Vec3::new(c, 0.0, s)
                    };
                    push += away * (cfg.push_mps * (1.0 - dist / reach));
                }
            });
            a.dir = want.normalize_or_zero();
            // Capped, so that a crowd coming the other way slows an agent and
            // nudges it aside but never turns it around.
            let most = cfg
                .push_mps
                .min(want.length().max(cfg.push_mps * 0.5) * 0.6);
            want += push.clamp_length_max(most);
            a.want = want.clamp_length_max(top);
        }
    }

    fn bodies(&self) -> Vec<Body> {
        self.agents
            .values()
            .map(|a| Body {
                pos: a.at.pos,
                vel: a.vel,
                radius: a.params.radius_m,
            })
            .collect()
    }

    /// Picks each agent's velocity from 29 candidates: the wanted one, nine
    /// headings up to 90° off its way at three speeds, and a stop. Never
    /// backwards: an agent facing oncoming traffic would run ahead of it.
    fn avoid(&mut self, mesh: &NavMesh, ids: &[u32], dt: f32) {
        let bodies = self.bodies();
        let grid = Grid::new(&bodies, CLOSE_GRID_M);
        let cfg = self.cfg;
        let mut near: Vec<(f32, usize)> = Vec::new();
        let mut others: Vec<Other> = Vec::new();
        let mut walls: Vec<(Vec3, Vec3)> = Vec::new();
        let mut all_walls: Vec<(Vec3, Vec3)> = Vec::new();
        let mut known: BTreeMap<PolyRef, (usize, usize)> = BTreeMap::new();
        for (i, a) in self.agents.values_mut().enumerate() {
            debug_assert!(i < ids.len());
            let me = bodies[i];
            let top = a.params.speed_mps;
            let sight = (top * cfg.horizon_s).min(SIGHT_M) + me.radius;
            let mut look = |reach: f32| {
                near.clear();
                grid.near(me.pos, reach, reach, |j, d| {
                    if j != i && (me.pos.y - bodies[j].pos.y).abs() < 2.0 {
                        // The nearest few, in order; ties by index. In a crowd
                        // most are farther than those already found.
                        if near.len() == cfg.neighbours as usize
                            && near.last().is_some_and(|n| (n.0, n.1) < (d, j))
                        {
                            return;
                        }
                        let at = near.partition_point(|n| (n.0, n.1) < (d, j));
                        if at < cfg.neighbours as usize {
                            near.truncate(cfg.neighbours as usize - 1);
                            near.insert(at, (d, j));
                        }
                    }
                });
                near.len() == cfg.neighbours as usize
            };
            // Whoever is not in the close circle is farther than all in it.
            if sight <= CLOSE_M || !look(CLOSE_M) {
                look(sight);
            }
            // Nobody to dodge: take the wanted velocity. The mesh stops it at
            // walls anyway.
            a.next = a.want;
            if near.is_empty() || top <= 0.0 {
                continue;
            }
            walls.clear();
            // A crowd shares a few polygons: look each one's walls up once.
            for &r in a.corridor.iter().take(2) {
                let (from, to) = *known.entry(r).or_insert_with(|| {
                    let from = all_walls.len();
                    mesh.walls(r, |p, q| all_walls.push((p, q)));
                    (from, all_walls.len())
                });
                walls.extend_from_slice(&all_walls[from..to]);
            }
            walls.truncate(8);
            // Straying costs more the slower the agent wants to go, or it would
            // rather stop than finish the last few metres.
            let scale = a.want.length().clamp(0.2 * top, top);
            // What happens after it arrives does not matter.
            let left = if a.whole && a.corridor.len() == 1 {
                flat(a.end - me.pos).length()
            } else {
                f32::MAX
            };
            others.clear();
            others.extend(near.iter().map(|&(_, j)| {
                let o = &bodies[j];
                let (d, r) = (flat(o.pos - me.pos), me.radius + o.radius);
                Other {
                    d,
                    c: d.length_squared() - r * r,
                    vel: o.vel,
                    // Two walkers each take half of the dodge; one standing
                    // still takes none.
                    walks: o.vel.length_squared() > 1.0,
                }
            }));
            let clear = 1.0 / (0.1 + cfg.horizon_s);
            // The cost of `v`, or anything not under `best` once it cannot be.
            let score = |v: Vec3, best: f32| {
                let base = cfg.w_want * (v - a.want).length() / scale
                    + cfg.w_keep * (v - a.vel).length() / top;
                if base >= best {
                    return base;
                }
                // Hitting anything sooner than this costs more than `best`;
                // a little under, so rounding never decides.
                let soonest = 0.999 / ((best - base) / cfg.w_hit + clear) - 0.1;
                let speed = v.length();
                let mut hit = cfg.horizon_s;
                for o in &others {
                    let rel = if o.walks {
                        v * 2.0 - me.vel - o.vel
                    } else {
                        v - o.vel
                    };
                    let t = circles(o.d, rel, o.c);
                    if t * speed < left {
                        hit = hit.min(t);
                        if hit < soonest {
                            return f32::MAX;
                        }
                    }
                }
                for &(p, q) in &walls {
                    hit = hit.min(segment(me.pos, v, p, q));
                }
                base + cfg.w_hit * (1.0 / (0.1 + hit) - clear)
            };
            let mut best = (score(a.want, f32::MAX), a.want);
            // Headings start from the wanted one, so equal scores keep it.
            let dir = if a.dir == Vec3::ZERO {
                a.want.normalize_or(Vec3::X)
            } else {
                a.dir
            };
            for speed in [1.0, 0.5, 0.2] {
                for (c, s) in HEADINGS.into_iter().filter(|h| h.0 >= 0.0) {
                    let v = Vec3::new(dir.x * c - dir.z * s, 0.0, dir.x * s + dir.z * c)
                        * (top * speed);
                    let k = score(v, best.0);
                    if k < best.0 {
                        best = (k, v);
                    }
                }
            }
            let k = score(Vec3::ZERO, best.0);
            if k < best.0 {
                best = (k, Vec3::ZERO);
            }
            a.next = best.1;
        }
        for a in self.agents.values_mut() {
            let most = a.params.accel_mps2 * dt;
            a.vel += (a.next - a.vel).clamp_length_max(most);
        }
    }

    /// Moves the agents, pushes overlapping ones apart and keeps everyone on
    /// the mesh.
    fn advance(&mut self, mesh: &NavMesh, ids: &[u32], dt: f32) {
        let mut b = self.bodies();
        for b in &mut b {
            b.pos += flat(b.vel) * dt;
        }
        let widest = b.iter().map(|b| b.radius).fold(0.0, f32::max);
        let mut grid = Grid::new(&b, GRID_M);
        for round in 0..PUSH_ROUNDS {
            if round > 0 {
                grid.refresh(&b);
            }
            let moves: Vec<Vec3> = (0..b.len())
                .map(|i| {
                    let me = b[i];
                    let (mut push, mut n) = (Vec3::ZERO, 0.0);
                    // Most are not even close: spare them the root.
                    let most = (me.radius + widest) * 1.001;
                    grid.near(me.pos, 2.0 * me.radius, most, |j, _| {
                        let o = b[j];
                        let d = flat(me.pos - o.pos);
                        let reach = me.radius + o.radius;
                        let dist = d.length();
                        if j == i || dist >= reach || (me.pos.y - o.pos.y).abs() >= 2.0 {
                            return;
                        }
                        let away = if dist > 1e-4 {
                            d / dist
                        } else {
                            let (c, s) = HEADINGS[ids[i] as usize % 16];
                            Vec3::new(c, 0.0, s)
                        };
                        push += away * ((reach - dist) * 0.5);
                        n += 1.0;
                    });
                    if n > 0.0 {
                        push * (0.7 + 0.3 / n)
                    } else {
                        push
                    }
                })
                .collect();
            for (b, m) in b.iter_mut().zip(moves) {
                b.pos += m;
            }
        }
        let mut visited = Vec::new();
        for (a, b) in self.agents.values_mut().zip(b) {
            if !mesh.is_valid(a.at.poly) {
                continue;
            }
            visited.clear();
            let Some(at) = move_along(mesh, a.at, b.pos, &mut visited) else {
                continue;
            };
            // What a wall took from the step comes off the velocity too.
            let made = flat(at.pos - a.at.pos) / dt;
            let meant = flat(b.pos - a.at.pos) / dt;
            // Only the part of it that ran into the wall: `meant` holds the
            // shoves too, and those are not the agent's own speed.
            let wall = made - meant;
            if wall.length_squared() > 1e-4 {
                let n = wall.normalize();
                a.vel -= n * a.vel.dot(n).min(0.0);
            }
            a.at = at;
            if matches!(a.goal, Goal::Go(_)) {
                a.strayed |= !a.corridor.contains(&at.poly);
                a.whole &= splice(&mut a.corridor, &visited);
            } else {
                a.corridor.clear();
                a.corridor.push(at.poly);
                a.whole = false;
            }
        }
    }

    /// The ids whose paths are waiting for a search.
    pub fn waiting(&self) -> BTreeSet<u32> {
        self.queue.iter().copied().collect()
    }
}

/// The velocity to follow `corners`: towards the first, leaning to the
/// second so turns are rounded, slowing for the end.
fn along(a: &Agent, corners: &[NavPoint], top: f32) -> Vec3 {
    let Some(first) = corners.first() else {
        return Vec3::ZERO;
    };
    let to = flat(first.pos - a.at.pos);
    let dist = to.length();
    let mut dir = to.normalize_or_zero();
    if let Some(second) = corners.get(1) {
        let after = flat(second.pos - first.pos).normalize_or_zero();
        // Within a couple of radii of a corner the next leg takes over.
        let lean = (1.0 - dist / (a.params.radius_m * 3.0)).clamp(0.0, 1.0);
        dir = (dir * (1.0 - lean) + after * lean).normalize_or_zero();
        return dir * top;
    }
    // The last corner: brake at the acceleration limit, v² = 2 a d.
    let brake = (2.0 * a.params.accel_mps2 * dist).sqrt();
    dir * top.min(brake * 0.8).min(dist * 20.0)
}

/// Replaces the start of `corridor` by the polygons just crossed, `visited`
/// (the last is where the agent is now), joined where the two last meet. False
/// if they do not: the corridor is then only where the agent is.
fn splice(corridor: &mut Vec<PolyRef>, visited: &[PolyRef]) -> bool {
    let Some(&here) = visited.last() else {
        return true;
    };
    let meet = corridor
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, r)| visited.iter().rposition(|v| v == r).map(|j| (i, j)));
    match meet {
        Some((i, j)) => {
            let ahead: Vec<PolyRef> = visited[j..].iter().rev().copied().collect();
            corridor.splice(..=i, ahead);
        }
        None => {
            corridor.clear();
            corridor.push(here);
        }
    }
    meet.is_some()
}

/// Replaces the start of `corridor` by the polygons a clear ray crosses from
/// it, if the ray meets the corridor again. False if not.
fn shortcut(corridor: &mut Vec<PolyRef>, crossed: &[PolyRef]) -> bool {
    let meet = corridor
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, r)| crossed.iter().position(|v| v == r).map(|j| (i, j)));
    if let Some((i, j)) = meet
        && i > 0
    {
        corridor.splice(..=i, crossed[..=j].iter().copied());
        return true;
    }
    false
}

/// When a circle at `d` is hit moving at `v` relative to it, s (`f32::MAX` for
/// never), with `c` its distance squared less its radius squared. Overlapping
/// already counts as now, unless `v`
/// parts them.
fn circles(d: Vec3, v: Vec3, c: f32) -> f32 {
    let v = flat(v);
    let closing = d.dot(v);
    if closing <= 0.0 {
        return f32::MAX;
    }
    if c < 0.0 {
        return 0.0;
    }
    let a = v.length_squared();
    let disc = closing * closing - a * c;
    if disc < 0.0 || a <= 1e-9 {
        return f32::MAX;
    }
    (closing - disc.sqrt()) / a
}

/// When a point at `p` moving at `v` crosses segment `a b`, s.
fn segment(p: Vec3, v: Vec3, a: Vec3, b: Vec3) -> f32 {
    let e = b - a;
    let den = v.x * e.z - v.z * e.x;
    // Only from the inside out.
    if den >= -1e-6 {
        return f32::MAX;
    }
    let (dx, dz) = (a.x - p.x, a.z - p.z);
    let t = (dx * e.z - dz * e.x) / den;
    let s = (dx * v.z - dz * v.x) / den;
    if t >= 0.0 && (0.0..=1.0).contains(&s) {
        t
    } else {
        f32::MAX
    }
}
