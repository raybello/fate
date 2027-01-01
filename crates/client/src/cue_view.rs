//! Objective cues in the world (FATE-158): the pulsing ground ring and the
//! dig path outline, drawn from [`fate_game::objective_cues`]'s targets
//! with the look in `data/objective_cues.ron`. Presentation only: it reads
//! the world and never writes it.
//!
//! Both are thin emissive boxes laid segment by segment on the terrain
//! (each end set on the ground under it, so a ring or a path follows the
//! slope), instanced per material. The objective colour has a few glow
//! levels for the ring's breath and the path's flow; the confirm colour
//! marks a ring the player is inside and a dug stretch.

use std::collections::BTreeMap;

use fate_core::{Mat4, Quat, Vec3};
use fate_game::objective_cues::{CueConfig, CueKind, CueTarget, CueTargetKind};
use fate_render::{Frame, MaterialDesc, MaterialId, MeshData, MeshId, Renderer};
use fate_sim::Shape;

/// Glow levels of the objective colour.
const LEVELS: usize = 8;
/// Height of a cue box, m.
const THICK_M: f32 = 0.04;
/// How far above a point the ground ray starts, m.
const RAY_UP_M: f32 = 6.0;
/// How far the ground ray reaches, m.
const RAY_LEN_M: f32 = 30.0;

struct Art {
    cube: MeshId,
    glow: [MaterialId; LEVELS],
    confirm: MaterialId,
    dug: MaterialId,
}

/// The cues' meshes and materials, and the ground under each ring.
#[derive(Default)]
pub struct CueView {
    art: Option<Art>,
    /// Ring key → the ground height at each segment end, and when sampled.
    ground: BTreeMap<(i32, i32, i32), (Vec<f32>, f64)>,
    /// Path point → ground height (re-sampled with the rings).
    path_ground: Vec<f32>,
    path_sampled: f64,
    /// Seconds since the scene started.
    t: f64,
    /// Last frame's rings, and rings the player reached that are gone (their
    /// objective done), lit in the confirm colour for a moment.
    prev_rings: Vec<CueTarget>,
    echoes: Vec<(CueTarget, f64)>,
    /// Draw nothing (the captures' "before" frames).
    pub hidden: bool,
    /// In a match (FATE-60): the player's vehicle. The cues are then the
    /// other vehicles ([`fate_game::objective_cues::match_targets`]), unless
    /// the activity has cues of its own.
    pub own_vehicle: Option<bevy_ecs::entity::Entity>,
    /// The targets this frame, for the HUD.
    pub targets: Vec<CueTarget>,
    /// Instances drawn last frame.
    pub instances: usize,
    /// CPU time of the last update and draw, ms.
    pub last_ms: f64,
}

/// sRGB `#rrggbb` to linear RGB.
fn linear(hex: &str) -> [f32; 3] {
    let c = fate_ui::theme::hex(hex);
    let l = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [l(c.r()), l(c.g()), l(c.b())]
}

fn theme_color(key: &str) -> [f32; 3] {
    linear(
        fate_ui::theme::ThemeFile::builtin()
            .color_of(key)
            .unwrap_or("#3FE6FF"),
    )
}

fn material(rgb: [f32; 3], glow: f32) -> MaterialDesc {
    MaterialDesc {
        roughness: 0.8,
        emissive: [rgb[0] * glow, rgb[1] * glow, rgb[2] * glow],
        ..MaterialDesc::solid([rgb[0] * 0.5, rgb[1] * 0.5, rgb[2] * 0.5])
    }
}

/// A box from `a` to `b` (its length), `width` across and [`THICK_M`] thick,
/// lying flat across its length.
fn segment(a: Vec3, b: Vec3, width: f32) -> Option<Mat4> {
    let d = b - a;
    let len = d.length();
    if len < 1e-3 {
        return None;
    }
    let flat = (d.x * d.x + d.z * d.z).sqrt();
    let yaw = (-d.z).atan2(d.x);
    let pitch = d.y.atan2(flat);
    Some(Mat4::from_scale_rotation_translation(
        Vec3::new(len, THICK_M, width),
        Quat::from_rotation_y(yaw) * Quat::from_rotation_z(pitch),
        (a + b) * 0.5,
    ))
}

/// A wall `height` tall standing on the line from `a` to `b`, `thick` thick.
fn wall(a: Vec3, b: Vec3, height: f32, thick: f32) -> Option<Mat4> {
    let d = b - a;
    let len = d.length();
    if len < 1e-3 {
        return None;
    }
    let flat = (d.x * d.x + d.z * d.z).sqrt();
    Some(Mat4::from_scale_rotation_translation(
        Vec3::new(len, height, thick),
        Quat::from_rotation_y((-d.z).atan2(d.x)) * Quat::from_rotation_z(d.y.atan2(flat)),
        (a + b) * 0.5 + Vec3::Y * (height * 0.5),
    ))
}

/// The ground under `p`: a ray down against the terrain and world, else
/// `p`'s own height.
fn ground_at(world: &fate_core::bevy_ecs::world::World, p: Vec3) -> f32 {
    use fate_sim::PhysicsWorld as _;
    let Some(ph) = world.get_resource::<fate_game::physics::Physics>() else {
        return p.y;
    };
    let filter = fate_sim::QueryFilter {
        groups: fate_sim::CollisionGroups::new(fate_sim::groups::ALL, fate_sim::groups::TERRAIN),
        exclude_body: None,
        exclude_sensors: true,
        exclude_fixed: false,
    };
    let from = p + Vec3::Y * RAY_UP_M;
    ph.world
        .raycast(from, Vec3::NEG_Y, RAY_LEN_M, filter)
        .map_or(p.y, |h| from.y - h.toi)
}

impl CueView {
    fn art(&mut self, r: &mut Renderer) -> &Art {
        self.art.get_or_insert_with(|| {
            let cfg = CueConfig::builtin();
            let obj = theme_color(&cfg.objective_color);
            let ok = theme_color(&cfg.confirm_color);
            let cube = MeshData::from_shape(&Shape::Cuboid(Vec3::splat(0.5))).expect("a box mesh");
            let glow = std::array::from_fn(|i| {
                let k = cfg.ring.pulse_low
                    + (1.0 - cfg.ring.pulse_low) * i as f32 / (LEVELS - 1) as f32;
                r.upload_material(&material(obj, cfg.glow * k))
            });
            Art {
                cube: r.upload_mesh(&cube),
                glow,
                confirm: r.upload_material(&material(ok, cfg.glow * cfg.ring.confirm_glow)),
                dug: r.upload_material(&material(ok, cfg.glow * cfg.path.dug_glow)),
            }
        })
    }

    /// Reads this frame's targets and draws their rings and paths; `dt` in
    /// seconds.
    pub fn draw(
        &mut self,
        world: &fate_core::bevy_ecs::world::World,
        r: &mut Renderer,
        f: &mut Frame,
        dt: f64,
    ) {
        let start = super::clock_ms();
        self.t += dt;
        if self.hidden {
            self.targets.clear();
            self.instances = 0;
            self.last_ms = 0.0;
            return;
        }
        // An activity with cues of its own (Scrapyard Brawl, Quarry Rush)
        // shows those online too; in any other match the cues are the
        // opponents.
        let brawl = world.contains_resource::<fate_game::brawl::BrawlRun>();
        let quarry = world.contains_resource::<fate_game::quarry::QuarryRun>();
        self.targets = match self.own_vehicle {
            Some(own) if brawl => fate_game::brawl::match_targets(world, own),
            Some(own) if !quarry => fate_game::objective_cues::match_targets(world, own),
            _ => fate_game::objective_cues::targets(world),
        };
        let cfg = CueConfig::builtin();
        // A ring that went while the player stood in it: its objective is
        // done; keep it lit in the confirm colour for a moment.
        let rings: Vec<CueTarget> = self
            .targets
            .iter()
            .filter(|t| cfg.shows(t.kind, CueKind::Ring) && t.radius > 0.0)
            .cloned()
            .collect();
        if let Some(p) = fate_game::objective_cues::player_pos(world) {
            for old in std::mem::take(&mut self.prev_rings) {
                let gone = !rings
                    .iter()
                    .any(|t| t.pos.distance(old.pos) < 0.5 && (t.radius - old.radius).abs() < 0.1);
                let near =
                    Vec3::new(p.x - old.pos.x, 0.0, p.z - old.pos.z).length() <= old.radius * 1.2;
                if gone && near {
                    self.echoes.push((
                        CueTarget {
                            inside: true,
                            ..old
                        },
                        self.t,
                    ));
                }
            }
        }
        self.prev_rings = rings;
        let hold = f64::from(cfg.ring.confirm_hold_s);
        let now = self.t;
        self.echoes.retain(|(_, at)| now - at < hold);
        // Instances by material: the glow levels, confirm, dug.
        let mut by: [Vec<Mat4>; LEVELS + 2] = std::array::from_fn(|_| Vec::new());
        let level = |k: f32| -> usize {
            let x = ((k - cfg.ring.pulse_low) / (1.0 - cfg.ring.pulse_low)).clamp(0.0, 1.0);
            (x * (LEVELS - 1) as f32).round() as usize
        };
        let targets = std::mem::take(&mut self.targets);
        let echoes: Vec<CueTarget> = self.echoes.iter().map(|(t, _)| t.clone()).collect();
        let mut live_rings = Vec::new();
        for t in targets.iter().chain(&echoes) {
            if cfg.shows(t.kind, CueKind::Ring) && t.radius > 0.0 {
                let key = (
                    (t.pos.x * 4.0) as i32,
                    (t.pos.z * 4.0) as i32,
                    (t.radius * 16.0) as i32,
                );
                live_rings.push(key);
                self.ring(world, t, key, &mut by, &level);
            }
            if cfg.shows(t.kind, CueKind::Path)
                && let Some(p) = &t.path
            {
                self.path(world, p, &mut by, &level);
            }
            if t.kind == CueTargetKind::Dig
                && let Some(p) = &t.path
                && let Some(i) = p.next()
            {
                // The start beacon: a lit post where to dig next.
                let at = p.points[i];
                let h = cfg.path.beacon_height_m;
                let w = cfg.path.beacon_width_m;
                let phase = (self.t as f32 / cfg.ring.pulse_s * std::f32::consts::TAU).sin();
                by[level(0.5 + 0.5 * phase)].push(Mat4::from_scale_rotation_translation(
                    Vec3::new(w, h, w),
                    Quat::IDENTITY,
                    at + Vec3::Y * (h * 0.5),
                ));
            }
        }
        self.ground.retain(|k, _| live_rings.contains(k));
        if !targets.iter().any(|t| t.path.is_some()) {
            self.path_ground.clear();
        }
        self.targets = targets;
        let art = self.art(r);
        let (cube, mats) = (art.cube, {
            let mut m = art.glow.to_vec();
            m.push(art.confirm);
            m.push(art.dug);
            m
        });
        self.instances = 0;
        for (inst, mat) in by.iter().zip(mats) {
            if !inst.is_empty() {
                self.instances += inst.len();
                f.draw_instanced(cube, mat, inst);
            }
        }
        self.last_ms = super::clock_ms() - start;
    }

    fn ring(
        &mut self,
        world: &fate_core::bevy_ecs::world::World,
        t: &CueTarget,
        key: (i32, i32, i32),
        by: &mut [Vec<Mat4>; LEVELS + 2],
        level: &dyn Fn(f32) -> usize,
    ) {
        let cfg = &CueConfig::builtin().ring;
        let n = cfg.segments as usize;
        let now = self.t;
        let radius = t.radius.max(cfg.min_radius_m);
        let stale = self
            .ground
            .get(&key)
            .is_none_or(|(_, at)| now - at > cfg.resample_s as f64);
        if stale {
            let hs = (0..n)
                .map(|i| {
                    let a = i as f32 / n as f32 * std::f32::consts::TAU;
                    ground_at(world, t.pos + Vec3::new(a.cos(), 0.0, a.sin()) * t.radius)
                })
                .collect();
            self.ground.insert(key, (hs, now));
        }
        let hs = &self.ground[&key].0;
        let at = |i: usize, r: f32| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let p = t.pos + Vec3::new(a.cos(), 0.0, a.sin()) * r;
            Vec3::new(p.x, hs[i % n] + cfg.lift_m, p.z)
        };
        let phase = (now as f32 / cfg.pulse_s).fract();
        let breath = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
        let (main, sweep) = if t.inside {
            (LEVELS, None)
        } else {
            (
                level(cfg.pulse_low + (1.0 - cfg.pulse_low) * breath),
                Some(phase),
            )
        };
        let wall_level = if t.inside {
            LEVELS
        } else {
            level(cfg.wall_glow)
        };
        for i in 0..n {
            let (a, b) = (at(i, radius), at(i + 1, radius));
            if let Some(m) = segment(a, b, cfg.width_m) {
                by[main].push(m);
            }
            if let Some(m) = wall(a, b, cfg.wall_m, THICK_M) {
                by[wall_level].push(m);
            }
        }
        // The sweep: a thinner ring travelling outwards and fading.
        if let Some(ph) = sweep {
            let r = radius * (1.0 + cfg.sweep_grow * ph);
            let fade = level(1.0 - ph * (1.0 - cfg.pulse_low));
            for i in (0..n).step_by(2) {
                if let Some(m) = segment(at(i, r), at(i + 1, r), cfg.sweep_width_m) {
                    by[fade].push(m);
                }
            }
        }
    }

    fn path(
        &mut self,
        world: &fate_core::bevy_ecs::world::World,
        p: &fate_game::objective_cues::CuePath,
        by: &mut [Vec<Mat4>; LEVELS + 2],
        level: &dyn Fn(f32) -> usize,
    ) {
        let style = &CueConfig::builtin().path;
        let resample = CueConfig::builtin().ring.resample_s as f64;
        if self.path_ground.len() != p.points.len() || self.t - self.path_sampled > resample {
            self.path_ground = p.points.iter().map(|q| ground_at(world, *q)).collect();
            self.path_sampled = self.t;
        }
        // Distance along the path at each point.
        let mut along = Vec::with_capacity(p.points.len());
        let mut s = 0.0f32;
        for (i, q) in p.points.iter().enumerate() {
            if i > 0 {
                s += (*q - p.points[i - 1]).length();
            }
            along.push(s);
        }
        let period = style.dash_m + style.gap_m;
        let flow = self.t as f32 * style.flow_mps;
        for i in 1..p.points.len() {
            let (a, b) = (p.points[i - 1], p.points[i]);
            let dir = (b - a).normalize_or_zero();
            let side = Vec3::new(-dir.z, 0.0, dir.x);
            let done = p.done[i - 1] && p.done[i];
            if done {
                // A dug stretch: its edges on the lip (the samples are on
                // the untouched ground) and a line along the trench floor,
                // in the confirm colour.
                let lift = Vec3::Y * style.lift_m;
                for e in [-1.0f32, 1.0] {
                    let off = side * style.edge_m * e;
                    if let Some(m) = segment(a + off + lift, b + off + lift, style.width_m * 0.6) {
                        by[LEVELS].push(m);
                    }
                }
                let floor = Vec3::Y * (style.lift_m - p.depth_m);
                if let Some(m) = segment(a + floor, b + floor, style.width_m * 0.5) {
                    by[LEVELS + 1].push(m);
                }
                continue;
            }
            // Not dug: dashes flowing towards the finish between two edge
            // lines, on the ground.
            let ground =
                |q: Vec3, j: usize| Vec3::new(q.x, self.path_ground[j] + style.lift_m, q.z);
            let (ga, gb) = (ground(a, i - 1), ground(b, i));
            for e in [-1.0f32, 1.0] {
                let off = side * style.edge_m * e;
                if let Some(m) = segment(ga + off, gb + off, style.width_m * 0.3) {
                    by[level(0.55)].push(m);
                }
            }
            let (s0, s1) = (along[i - 1], along[i]);
            let len = (s1 - s0).max(1e-3);
            // Dash starts in this stretch: k * period + flow.
            let mut k = ((s0 - flow) / period).floor();
            loop {
                let d0 = k * period + flow;
                if d0 >= s1 {
                    break;
                }
                let (c0, c1) = (d0.max(s0), (d0 + style.dash_m).min(s1));
                if c1 > c0 {
                    let pa = ga.lerp(gb, (c0 - s0) / len);
                    let pb = ga.lerp(gb, (c1 - s0) / len);
                    // Brighter towards the dash's head.
                    if let Some(m) = segment(pa, pb, style.width_m) {
                        by[LEVELS - 1].push(m);
                    }
                }
                k += 1.0;
            }
        }
    }
}
