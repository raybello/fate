//! `render.showcase` (FATE-30): a client-only scene that shows every Phase 1
//! renderer feature at once, for screenshots and frame-time captures.
//!
//! - the Dead Town's roads, lots and buildings, with two-material triplanar blending (road, grass,
//!   dirt, rock) and cascaded shadows;
//! - the art pickup from its glb (textured parts), parked, with dirt,
//!   scorch and scratch decals;
//! - a row of pickups receding past the LOD distance, drawn merged;
//! - glowing alien crystals (emissive, through bloom);
//! - dust kicked up behind the pickup and spark bursts;
//! - the gradient sky with distance and height fog.
//!
//! It stands in the Dead Town at the spawn (FATE-28): the layout is worked
//! out from the generator's gas station and wreck placements.

use fate_core::{Mat4, Quat, Vec3};
use fate_render::{
    Blend, Decal, DecalKind, Frame, GlbModel, MaterialDesc, MaterialId, MeshData, MeshId,
    OrbitCamera, PartGroupId, ParticleBurst, ParticleShape, PostEffectId, Renderer,
};

use super::terrain_view::TerrainView;

/// A built-in post effect for the slot: a brief white flash with a
/// chromatic split, as a stand-in until FATE-105 ports impact-frame.
pub const FLASH_WGSL: &str = r#"
fn post_effect(uv: vec2<f32>) -> vec4<f32> {
    let k = post.p[0].x;
    let c = uv - vec2<f32>(0.5);
    let off = c * 0.012 * k;
    let r = textureSampleLevel(src, samp, uv + off, 0.0).r;
    let g = textureSampleLevel(src, samp, uv, 0.0).g;
    let b = textureSampleLevel(src, samp, uv - off, 0.0).b;
    let vignette = 1.0 - dot(c, c) * 1.6 * k;
    let flash = mix(vec3<f32>(r, g, b), vec3<f32>(1.0, 0.97, 0.92), k * 0.35);
    return vec4<f32>(flash * vignette, 1.0);
}
"#;

/// The showcase's parked pickup.
const PICKUP_GLB: &str = "assets/vehicles/pickup/pickup.glb";

/// One glb, uploaded, as the draws of each primitive.
pub struct UploadedModel {
    /// Parsed model (CPU meshes, for part groups).
    pub model: std::sync::Arc<GlbModel>,
    /// Per node: one (mesh, material) per primitive.
    pub draws: std::collections::BTreeMap<String, Vec<(MeshId, MaterialId)>>,
}

/// A glb parsed and its textures' mip chains built, ready to upload.
struct Prepared {
    model: std::sync::Arc<GlbModel>,
    mips: Vec<Vec<Vec<u8>>>,
}

/// Where a glb's preparation stands.
enum Prep {
    /// On the job pool (threaded builds).
    Running(fate_core::JobHandle<Option<Prepared>>),
    /// Raw glb bytes waiting for the frame budget before parsing (single-threaded web).
    Pending(Vec<u8>),
    /// Stepped within a budget each frame ([`pump`]), on the single-threaded
    /// web build, where a job would run inline and stall the frame.
    Slicing(Box<fate_render::GlbPrep>),
    Done(Option<std::sync::Arc<Prepared>>),
}

/// The single-threaded web build's per-frame time for preparing glbs, ms
/// (FATE-131): a large model's textures took a whole frame of about a second.
pub const GLB_SLICE_BUDGET_MS: f64 = 4.0;

fn finished(prep: fate_render::GlbPrep, path: &str) -> Prepared {
    let (mut model, mips) = prep.finish();
    let lods = fate_core::lods::ModelLods::builtin();
    model.set_lod_distances(&lods.steps(path), lods.far_level(path));
    Prepared {
        model: std::sync::Arc::new(model),
        mips,
    }
}

thread_local! {
    /// Prepared glbs by path (FATE-131): parsing a glb, decoding its
    /// textures and building their mip chains took up to 300 ms in the
    /// frame that first drew it. Natively that now runs on the job pool,
    /// once per path, and the model shows (primer grey until then) when it
    /// is ready; the single-threaded web build runs the job inline.
    static PREPARED: std::cell::RefCell<std::collections::BTreeMap<String, Prep>> =
        Default::default();
}

/// Headless-capture mode (the default), off in the interactive native
/// client and the frame profiler. When on, [`prepared`] waits for a glb's
/// job, and new terrain meshes upload without the per-frame budget, so a
/// capture renders the same frame on any machine. When off, a glb returns
/// `None` until its job is done and uploads keep to the budget, so the frame
/// never waits on either.
pub static WAIT_FOR_MODELS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

/// The prepared glb at `path`: starts preparing it on first call; `None`
/// until it is ready, or for good if it failed.
fn prepared(path: &str) -> Option<std::sync::Arc<Prepared>> {
    PREPARED.with(|cell| {
        let mut map = cell.borrow_mut();
        if !map.contains_key(path) {
            let super::assets::Fetch::Ready(bytes) = super::assets::file(path) else {
                return None;
            };
            let name = path.to_string();
            if fate_core::jobs::THREADED {
                let bytes = bytes.to_vec();
                let job = fate_core::JobPool::global().spawn(move || {
                    let _p = fate_core::prof::span("render glb prepare");
                    let mut prep = fate_render::GlbPrep::new(&bytes)
                        .map_err(|e| eprintln!("{name}: {e}"))
                        .ok()?;
                    prep.step(&|| 0.0, f64::INFINITY)
                        .map_err(|e| eprintln!("{name}: {e}"))
                        .ok()?;
                    Some(finished(prep, &name))
                });
                map.insert(path.to_string(), Prep::Running(job));
            } else {
                map.insert(path.to_string(), Prep::Pending(bytes.to_vec()));
            }
        }
        let entry = map.get_mut(path).expect("inserted");
        if matches!(entry, Prep::Running(_)) {
            let wait = WAIT_FOR_MODELS.load(std::sync::atomic::Ordering::Relaxed);
            let Prep::Running(job) = std::mem::replace(entry, Prep::Done(None)) else {
                unreachable!()
            };
            let mut job = job;
            if wait {
                *entry = Prep::Done(job.join().map(std::sync::Arc::new));
            } else if let Some(d) = job.try_take() {
                *entry = Prep::Done(d.map(std::sync::Arc::new));
            } else {
                *entry = Prep::Running(job);
                return None;
            }
        }
        // A capture waits for a pending or sliced preparation too.
        if matches!(entry, Prep::Pending(_) | Prep::Slicing(_))
            && WAIT_FOR_MODELS.load(std::sync::atomic::Ordering::Relaxed)
        {
            let prev = std::mem::replace(entry, Prep::Done(None));
            let prep = match prev {
                Prep::Pending(bytes) => fate_render::GlbPrep::new(&bytes).ok(),
                Prep::Slicing(prep) => Some(*prep),
                _ => unreachable!(),
            };
            if let Some(mut prep) = prep
                && prep.step(&|| 0.0, f64::INFINITY).is_ok()
            {
                *entry = Prep::Done(Some(std::sync::Arc::new(finished(prep, path))));
            }
        }
        match entry {
            Prep::Done(p) => p.clone(),
            Prep::Running(_) | Prep::Pending(_) | Prep::Slicing(_) => None,
        }
    })
}

/// Steps the sliced glb preparations (the single-threaded web build) for at
/// most `budget_ms` of `clock` (ms) this frame. Call once a frame.
pub fn pump(clock: fn() -> f64, budget_ms: f64) {
    if budget_ms <= 0.0 {
        return;
    }
    PREPARED.with(|cell| {
        let mut map = cell.borrow_mut();
        let t0 = clock();
        for (name, entry) in map.iter_mut() {
            let left = budget_ms - (clock() - t0);
            if left <= 0.0 {
                break;
            }
            if matches!(entry, Prep::Pending(_)) {
                let Prep::Pending(bytes) = std::mem::replace(entry, Prep::Done(None)) else {
                    unreachable!()
                };
                match fate_render::GlbPrep::new(&bytes) {
                    Ok(prep) => *entry = Prep::Slicing(Box::new(prep)),
                    Err(e) => {
                        tracing::warn!("{name}: {e}");
                        continue;
                    }
                }
            }
            let left = budget_ms - (clock() - t0);
            if left <= 0.0 {
                break;
            }
            if !matches!(entry, Prep::Slicing(_)) {
                continue;
            }
            let Prep::Slicing(mut prep) = std::mem::replace(entry, Prep::Done(None)) else {
                unreachable!()
            };
            match prep.step(&clock, left) {
                Ok(true) => *entry = Prep::Done(Some(std::sync::Arc::new(finished(*prep, name)))),
                Ok(false) => *entry = Prep::Slicing(prep),
                Err(e) => tracing::warn!("glb: {e}"),
            }
        }
    })
}

/// How many glbs are still being prepared. Takes in finished jobs: nothing
/// may draw the model any more (a player's own vehicle took the scene
/// one's place, FATE-60), and it would count as loading for good.
pub fn preparing() -> usize {
    PREPARED.with(|cell| {
        let mut map = cell.borrow_mut();
        for entry in map.values_mut() {
            if let Prep::Running(job) = entry
                && let Some(d) = job.try_take()
            {
                *entry = Prep::Done(d.map(std::sync::Arc::new));
            }
        }
        map.values()
            .filter(|p| matches!(p, Prep::Running(_) | Prep::Pending(_) | Prep::Slicing(_)))
            .count()
    })
}

impl UploadedModel {
    /// Parses and uploads the glb at repo path `path` (FATE-119: loaded
    /// by [`super::assets`]). `None` while it is still on its way (web),
    /// being prepared on a job (native), or when it failed; callers try
    /// again on a later frame.
    pub fn load(r: &mut Renderer, path: &str) -> Option<Self> {
        let p = prepared(path)?;
        #[cfg(target_arch = "wasm32")]
        let draws = if WAIT_FOR_MODELS.load(std::sync::atomic::Ordering::Relaxed) {
            r.upload_glb_prepared(&p.model, &p.mips)
        } else {
            let budget = super::stream_budget(GLB_SLICE_BUDGET_MS);
            r.upload_glb_budgeted(path, &p.model, &p.mips, super::clock_ms, budget)?
        };
        #[cfg(not(target_arch = "wasm32"))]
        let draws = r.upload_glb_prepared(&p.model, &p.mips);
        Some(Self {
            model: p.model.clone(),
            draws,
        })
    }

    /// Registers every node as one part group, each at its model pose.
    /// Returns the group and, per primitive, its model-space pose.
    pub fn whole_group(&self, r: &mut Renderer) -> (PartGroupId, Vec<Mat4>) {
        let mut parts = Vec::new();
        let mut poses = Vec::new();
        for (name, node) in &self.model.nodes {
            let Some(draws) = self.draws.get(name) else {
                continue;
            };
            for ((mesh, mat), (data, _)) in draws.iter().zip(&node.primitives) {
                parts.push((*mesh, data, *mat, node.world));
                poses.push(node.world);
            }
        }
        (r.register_part_group(&parts), poses)
    }
}

/// The showcase scene's state.
pub struct Showcase {
    /// The terrain.
    pub terrain: TerrainView,
    layout: Layout,
    pickup: Option<(PartGroupId, Vec<Mat4>)>,
    crystal: MeshId,
    crystal_mat: MaterialId,
    flash: PostEffectId,
    frame: u64,
    /// Show the post-slot flash every few seconds.
    pub flash_on: bool,
}

/// Ground height under view point `(x, z)`, in view metres.
fn ground(t: &TerrainView, x: f32, z: f32) -> f32 {
    let o = t.origin_offset();
    t.height(x + o.x, z + o.z) - o.y
}

/// Where everything goes, worked out from the Dead Town's layout.
struct Layout {
    /// The parked pickup in front of the gas station.
    near: Mat4,
    /// A convoy down the main road, past the LOD distance.
    convoy: Vec<Mat4>,
    /// The crystal cluster and the blast mark, beside wrecks.
    crystals: Vec3,
    blast: Vec3,
    /// Street axes (unit vectors along the grid).
    along: Vec3,
    across: Vec3,
}

impl Layout {
    fn new(t: &TerrainView) -> Self {
        let place = |p: Vec3, yaw: f32| {
            Mat4::from_rotation_translation(
                Quat::from_rotation_y(yaw),
                Vec3::new(p.x, ground(t, p.x, p.z), p.z),
            )
        };
        let (gas, rot) = t
            .placements("gas_station")
            .first()
            .copied()
            .unwrap_or((Vec3::ZERO, Quat::IDENTITY));
        let along = rot * Vec3::Z;
        let across = rot * Vec3::X;
        let yaw = along.x.atan2(along.z);
        // On the forecourt road, nosed towards the pumps at an angle.
        let near_at = gas + along * 17.0 + across * 5.0;
        let near = place(near_at, yaw + std::f32::consts::PI + 0.45);
        let convoy = (0..8)
            .map(|k| {
                let d = 22.0 + k as f32 * 17.0;
                let side = if k % 2 == 0 { -2.5 } else { 2.5 };
                place(
                    gas + along * 17.0 - across * d + along * side,
                    yaw + std::f32::consts::FRAC_PI_2 + 0.08 * k as f32,
                )
            })
            .collect();
        // The crystals and the blast mark flank the pickup, in the view the
        // camera has (from behind and to the side, looking at the station).
        let back = (along + across * 0.75).normalize();
        let side = Vec3::Y.cross(back).normalize();
        let lift = |p: Vec3| Vec3::new(p.x, ground(t, p.x, p.z), p.z);
        Self {
            near,
            convoy,
            crystals: lift(near_at - back * 4.0 - side * 5.0),
            blast: lift(near_at - back * 6.0 + side * 6.5),
            along,
            across,
        }
    }
}

impl Showcase {
    /// Builds the scene and its starting camera.
    pub fn new(r: &mut Renderer, seed: u64) -> (Self, OrbitCamera) {
        // The Dead Town at the spawn (FATE-28), with its buildings and wrecks.
        let mut terrain = TerrainView::new(seed, (0.0, 0.0), [128.0, 256.0, 512.0], false, None);
        terrain.prime(r);
        let layout = Layout::new(&terrain);
        let pickup = UploadedModel::load(r, PICKUP_GLB).map(|m| m.whole_group(r));
        let crystal = r.upload_mesh(&crystal_mesh());
        let crystal_mat = r.upload_material(&MaterialDesc {
            base_color: [0.05, 0.25, 0.35, 1.0],
            roughness: 0.2,
            metallic: 0.0,
            emissive: [0.4, 2.6, 3.4],
            ..MaterialDesc::default()
        });
        let flash = r.register_post_effect("flash", FLASH_WGSL);
        let near = layout.near.w_axis.truncate();
        // Behind the pickup, looking past it at the gas station.
        let back = (layout.along + layout.across * 0.75).normalize();
        let camera = OrbitCamera {
            target: near + Vec3::Y * 1.2 - layout.along * 4.0,
            yaw: back.x.atan2(back.z),
            pitch: 0.2,
            distance: 15.0,
        };
        let mut s = Self {
            terrain,
            layout,
            pickup,
            crystal,
            crystal_mat,
            flash,
            frame: 0,
            flash_on: false,
        };
        s.place_decals(r);
        (s, camera)
    }

    fn place_decals(&mut self, r: &mut Renderer) {
        let root = self.layout.near;
        let on = |local: Vec3, n: Vec3, size: Vec3, kind| {
            let n = root.transform_vector3(n);
            Decal::on_surface(root.transform_point3(local), n, size, kind)
        };
        // Mud up the left flank, a scorch on the hood, scratches on the door.
        r.add_decal(on(
            Vec3::new(-0.95, 0.55, 0.6),
            Vec3::NEG_X,
            Vec3::new(1.6, 0.5, 2.6),
            DecalKind::Dirt,
        ));
        r.add_decal(on(
            Vec3::new(0.0, 1.15, -1.75),
            Vec3::Y,
            Vec3::new(1.0, 0.6, 1.0),
            DecalKind::Scorch,
        ));
        r.add_decal(on(
            Vec3::new(-0.95, 0.9, -0.4),
            Vec3::NEG_X,
            Vec3::new(1.0, 0.4, 1.1),
            DecalKind::Scratch,
        ));
        // Tyre marks behind it and a blast mark by a wreck.
        for k in 0..3u32 {
            let p = root.transform_point3(Vec3::new(0.0, 0.0, 4.0 + k as f32 * 2.6));
            let mut d = Decal::on_surface(
                Vec3::new(p.x, ground(&self.terrain, p.x, p.z), p.z),
                Vec3::Y,
                Vec3::new(2.2, 1.5, 2.8),
                DecalKind::Dirt,
            );
            d.seed = 11 + k;
            r.add_decal(d);
        }
        r.add_decal(Decal::on_surface(
            self.layout.blast,
            Vec3::Y,
            Vec3::new(4.0, 2.0, 4.0),
            DecalKind::Scorch,
        ));
    }

    /// One frame of effects: dust behind the pickup, spark bursts.
    pub fn update(&mut self, r: &mut Renderer) {
        // The pickup's glb streams in on the web (FATE-119).
        if self.pickup.is_none() {
            self.pickup = UploadedModel::load(r, PICKUP_GLB).map(|m| m.whole_group(r));
        }
        self.frame += 1;
        let root = self.layout.near;
        if self.frame.is_multiple_of(3) {
            for wheel in [Vec3::new(-0.8, 0.1, 1.6), Vec3::new(0.8, 0.1, 1.6)] {
                r.emit_particles(&ParticleBurst {
                    origin: root.transform_point3(wheel),
                    spread: Vec3::new(0.3, 0.05, 0.3),
                    count: 3,
                    velocity: root.transform_vector3(Vec3::new(0.0, 0.8, 1.5)),
                    velocity_jitter: 0.6,
                    lifetime: (1.6, 2.6),
                    size: (0.25, 1.1),
                    color_start: [0.55, 0.45, 0.33, 0.55],
                    color_end: [0.6, 0.52, 0.42, 0.0],
                    gravity: -0.15,
                    drag: 1.2,
                    blend: Blend::Alpha,
                    shape: ParticleShape::Soft,
                    spin: 0.8,
                    seed: self.frame as u32,
                });
            }
        }
        if self.frame % 45 == 1 {
            r.emit_particles(&ParticleBurst {
                origin: self.layout.blast + Vec3::Y * 0.5,
                spread: Vec3::splat(0.1),
                count: 70,
                velocity: Vec3::new(0.0, 3.0, 0.0),
                velocity_jitter: 5.0,
                lifetime: (0.4, 1.0),
                size: (0.05, 0.02),
                color_start: [6.0, 3.2, 1.2, 1.0],
                color_end: [3.0, 0.6, 0.1, 0.0],
                gravity: 9.81,
                drag: 0.6,
                blend: Blend::Additive,
                shape: ParticleShape::Spark,
                spin: 0.0,
                seed: self.frame as u32 + 7,
            });
            // Resonance glow at the crystals: cyan and violet.
            r.emit_particles(&ParticleBurst {
                origin: self.layout.crystals + Vec3::Y * 1.2,
                spread: Vec3::new(1.2, 0.8, 1.2),
                count: 24,
                velocity: Vec3::new(0.0, 0.6, 0.0),
                velocity_jitter: 0.3,
                lifetime: (1.2, 2.0),
                size: (0.12, 0.02),
                color_start: [0.6, 1.6, 3.0, 1.0],
                color_end: [1.6, 0.4, 2.8, 0.0],
                gravity: -0.2,
                drag: 0.5,
                blend: Blend::Additive,
                shape: ParticleShape::Soft,
                spin: 0.0,
                seed: self.frame as u32 + 11,
            });
        }
    }

    /// Queues the scene's draws.
    pub fn draw(&self, f: &mut Frame) {
        self.terrain.draw(f);
        if let Some((group, poses)) = &self.pickup {
            let place = |root: Mat4| poses.iter().map(|p| root * *p).collect::<Vec<_>>();
            f.draw_parts(*group, self.layout.near, &place(self.layout.near));
            for root in &self.layout.convoy {
                f.draw_parts(*group, *root, &place(*root));
            }
        }
        let c = self.layout.crystals;
        for (i, (dx, dz)) in [(0.0, 0.0), (-1.5, 1.5), (1.0, 2.0), (-2.0, -0.8)]
            .into_iter()
            .enumerate()
        {
            let (x, z) = (c.x + dx, c.z + dz);
            let y = ground(&self.terrain, x, z);
            let s = 1.0 - i as f32 * 0.18;
            f.draw(
                self.crystal,
                self.crystal_mat,
                Mat4::from_scale_rotation_translation(
                    Vec3::new(s, s * 1.8, s),
                    Quat::from_rotation_z(0.25 * i as f32 - 0.3) * Quat::from_rotation_y(i as f32),
                    Vec3::new(x, y + 0.5 * s, z),
                ),
            );
        }
        if self.flash_on {
            let t = (self.frame % 120) as f32 / 120.0;
            let k = (1.0 - t * 4.0).max(0.0);
            if k > 0.0 {
                f.post_effect(self.flash, [k, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
            }
        }
    }
}

/// A six-sided crystal spike, about 1 m tall.
fn crystal_mesh() -> MeshData {
    let mut m = MeshData::default();
    let ring: Vec<Vec3> = (0..6)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 6.0;
            Vec3::new(a.cos() * 0.25, 0.0, a.sin() * 0.25)
        })
        .collect();
    let (top, bottom) = (Vec3::new(0.0, 0.7, 0.0), Vec3::new(0.0, -0.3, 0.0));
    for i in 0..6 {
        let (a, b) = (ring[i], ring[(i + 1) % 6]);
        for (p, q, apex) in [(a, b, top), (a, b, bottom)] {
            // Wind each face counter-clockwise seen from outside.
            let centre = (p + q + apex) / 3.0;
            let out = Vec3::new(centre.x, 0.0, centre.z);
            let (p, q) = if (q - p).cross(apex - p).dot(out) < 0.0 {
                (q, p)
            } else {
                (p, q)
            };
            let n = (q - p).cross(apex - p).normalize();
            let base = m.positions.len() as u32;
            for v in [p, q, apex] {
                m.positions.push(v.to_array());
                m.normals.push(n.to_array());
                m.uvs.push([0.0, 0.0]);
            }
            m.indices.extend([base, base + 1, base + 2]);
        }
    }
    m
}
