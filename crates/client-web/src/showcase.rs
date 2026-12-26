//! `render.showcase` (FATE-30): a client-only scene that shows every Phase 1
//! renderer feature at once, for screenshots and frame-time captures.
//!
//! - the test terrain with two-material triplanar blending (road, grass,
//!   dirt, rock) and cascaded shadows;
//! - the art pickup from its glb (textured parts), parked, with dirt,
//!   scorch and scratch decals;
//! - a row of pickups receding past the LOD distance, drawn merged;
//! - glowing alien crystals (emissive, through bloom);
//! - dust kicked up behind the pickup and spark bursts;
//! - the gradient sky with distance and height fog.
//!
//! The Dead Town (FATE-28) replaces this terrain once it lands.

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

/// One glb, uploaded, as the draws of each primitive.
pub struct UploadedModel {
    /// Parsed model (CPU meshes, for part groups).
    pub model: GlbModel,
    /// Per node: one (mesh, material) per primitive.
    pub draws: std::collections::BTreeMap<String, Vec<(MeshId, MaterialId)>>,
}

impl UploadedModel {
    /// Parses and uploads the glb at repo path `path` from the game's
    /// embedded models.
    pub fn load(r: &mut Renderer, path: &str) -> Option<Self> {
        let bytes = fate_game::content::MODELS
            .iter()
            .find(|(p, _)| *p == path)?
            .1;
        let model = GlbModel::parse(bytes)
            .map_err(|e| eprintln!("{path}: {e}"))
            .ok()?;
        let draws = r.upload_glb(&model);
        Some(Self { model, draws })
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
    pickup: Option<(PartGroupId, Vec<Mat4>)>,
    crystal: MeshId,
    crystal_mat: MaterialId,
    flash: PostEffectId,
    frame: u64,
    /// Show the post-slot flash every few seconds.
    pub flash_on: bool,
}

fn ground(t: &TerrainView, x: f32, z: f32) -> f32 {
    t.height(x, z)
}

impl Showcase {
    /// Builds the scene and its starting camera.
    pub fn new(r: &mut Renderer, seed: u64) -> (Self, OrbitCamera) {
        let mut terrain = TerrainView::new(seed, (0.0, 0.0), [128.0, 256.0, 512.0], false, None);
        // The showcase places its own vehicles; keep the town's buildings out.
        terrain.set_prefabs(false);
        terrain.prime(r);
        let pickup =
            UploadedModel::load(r, "assets/vehicles/pickup/pickup.glb").map(|m| m.whole_group(r));
        let crystal = r.upload_mesh(&crystal_mesh());
        let crystal_mat = r.upload_material(&MaterialDesc {
            base_color: [0.05, 0.25, 0.35, 1.0],
            roughness: 0.2,
            metallic: 0.0,
            emissive: [0.4, 2.6, 3.4],
            ..MaterialDesc::default()
        });
        let flash = r.register_post_effect("flash", FLASH_WGSL);
        let mut s = Self {
            terrain,
            pickup,
            crystal,
            crystal_mat,
            flash,
            frame: 0,
            flash_on: false,
        };
        s.place_decals(r);
        let target = Vec3::new(2.0, ground(&s.terrain, 2.0, 6.0) + 1.0, 6.0);
        (
            s,
            OrbitCamera {
                target,
                yaw: 0.85,
                pitch: 0.22,
                distance: 11.0,
            },
        )
    }

    fn pickup_pose(&self, x: f32, z: f32, yaw: f32) -> Mat4 {
        let y = ground(&self.terrain, x, z);
        Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), Vec3::new(x, y, z))
    }

    fn place_decals(&mut self, r: &mut Renderer) {
        let root = self.pickup_pose(2.0, 6.0, 0.4);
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
        // Tyre marks and a blast mark on the ground.
        for k in 0..3 {
            let z = 9.5 + k as f32 * 2.6;
            let x = 1.4 + k as f32 * 0.7;
            let y = ground(&self.terrain, x, z);
            let mut d = Decal::on_surface(
                Vec3::new(x, y, z),
                Vec3::Y,
                Vec3::new(2.2, 1.5, 2.8),
                DecalKind::Dirt,
            );
            d.seed = 11 + k;
            r.add_decal(d);
        }
        let (bx, bz) = (-6.0, 2.0);
        r.add_decal(Decal::on_surface(
            Vec3::new(bx, ground(&self.terrain, bx, bz), bz),
            Vec3::Y,
            Vec3::new(4.0, 2.0, 4.0),
            DecalKind::Scorch,
        ));
    }

    /// One frame of effects: dust behind the pickup, spark bursts.
    pub fn update(&mut self, r: &mut Renderer) {
        self.frame += 1;
        let root = self.pickup_pose(2.0, 6.0, 0.4);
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
            let p = Vec3::new(-6.0, ground(&self.terrain, -6.0, 2.0) + 0.5, 2.0);
            r.emit_particles(&ParticleBurst {
                origin: p,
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
                origin: Vec3::new(-9.0, ground(&self.terrain, -9.0, 9.0) + 1.2, 9.0),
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
            let near = self.pickup_pose(2.0, 6.0, 0.4);
            f.draw_parts(*group, near, &place(near));
            // A convoy receding past the LOD distance.
            for k in 0..8 {
                let z = -12.0 - k as f32 * 16.0;
                let x = 6.0 + (k % 2) as f32 * 4.0;
                let root = self.pickup_pose(x, z, 0.1 * k as f32);
                f.draw_parts(*group, root, &place(root));
            }
        }
        for (i, (x, z)) in [(-9.0, 9.0), (-10.5, 10.5), (-8.0, 11.0), (-11.0, 8.2)]
            .into_iter()
            .enumerate()
        {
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
