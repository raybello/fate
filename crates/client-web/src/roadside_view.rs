//! The power cables between the open world's pylons (FATE-128): the lines
//! [`fate_world::roadside`] lays along the roads, each span hung as a
//! parabola that sags `sag` per metre of span, one wire each side per arm of
//! the pylon. Presentation only: the cables never collide, so they are the
//! client's alone, drawn out to the preset's prop distance as thin dark
//! boxes, instanced in one draw.

use fate_core::{Mat4, Quat, Vec2, Vec3, WorldOrigin, WorldPos};
use fate_game::foliage::Foliage;
use fate_render::{Frame, GraphicsTable, MaterialDesc, MaterialId, MeshData, MeshId, Renderer};
use fate_sim::Shape;
use fate_world::roadside::{RoadsideParams, layout};
use fate_world::voxel::I64Vec3;

/// Wire thickness, m.
const WIRE_M: f32 = 0.05;
/// Segments per span near the camera, and beyond [`FAR_SEGMENTS_M`].
const SEGMENTS: usize = 8;
const FAR_SEGMENTS: usize = 3;
/// Spans farther than this get [`FAR_SEGMENTS`], m.
const FAR_SEGMENTS_M: f32 = 160.0;

/// The cables, drawn.
#[derive(Default)]
pub struct RoadsideView {
    art: Option<(MeshId, MaterialId)>,
    /// This frame's wire segments.
    wires: Vec<Mat4>,
    /// Spans drawn last frame (for the stats).
    pub spans: usize,
}

/// A box from `a` to `b`, [`WIRE_M`] thick.
fn wire(a: Vec3, b: Vec3) -> Option<Mat4> {
    let d = b - a;
    let len = d.length();
    if len < 1e-3 {
        return None;
    }
    let flat = (d.x * d.x + d.z * d.z).sqrt();
    Some(Mat4::from_scale_rotation_translation(
        Vec3::new(len, WIRE_M, WIRE_M),
        Quat::from_rotation_y((-d.z).atan2(d.x)) * Quat::from_rotation_z(d.y.atan2(flat)),
        (a + b) * 0.5,
    ))
}

impl RoadsideView {
    /// Gathers the wires to draw around `eye` (local coordinates).
    pub fn frame(&mut self, r: &mut Renderer, app: &fate_core::App, eye: Vec3) {
        self.wires.clear();
        self.spans = 0;
        let Some(foliage) = app.world.get_resource::<Foliage>() else {
            return;
        };
        if self.art.is_none() {
            let cube = MeshData::from_shape(&Shape::Cuboid(Vec3::splat(0.5))).expect("a box mesh");
            let mat = r.upload_material(&MaterialDesc {
                roughness: 0.55,
                metallic: 0.6,
                ..MaterialDesc::solid([0.05, 0.05, 0.055])
            });
            self.art = Some((r.upload_mesh(&cube), mat));
        }
        let origin = *app.world.resource::<WorldOrigin>();
        let far = GraphicsTable::builtin().preset(r.preset()).prop_distance_m;
        let pp = &RoadsideParams::builtin().power;
        let at = origin.to_world(eye);
        let at = at.chunk.as_vec3() * fate_core::CHUNK_SIZE + at.local;
        let local = |v: Vec3| origin.to_local(WorldPos::new(I64Vec3::ZERO, v));
        let l = layout(&foliage.generator);
        for line in &l.lines {
            for k in 1..line.pylons.len() {
                let (p0, p1) = (line.pylons[k - 1], line.pylons[k]);
                let mid = (p0 + p1) * 0.5;
                let d = Vec2::new(mid.x - at.x, mid.z - at.z).length();
                if d > far {
                    continue;
                }
                self.spans += 1;
                let n = if d > FAR_SEGMENTS_M {
                    FAR_SEGMENTS
                } else {
                    SEGMENTS
                };
                let across = |dir: Vec2| Vec3::new(-dir.y, 0.0, dir.x);
                let (a0, a1) = (across(line.dirs[k - 1]), across(line.dirs[k]));
                let span = Vec2::new(p1.x - p0.x, p1.z - p0.z).length();
                let sag = pp.sag * span;
                for (&off, &h) in pp.attach_across_m.iter().zip(&pp.attach_height_m) {
                    for side in [-1.0f32, 1.0] {
                        let s = local(p0 + a0 * off * side + Vec3::Y * h);
                        let e = local(p1 + a1 * off * side + Vec3::Y * h);
                        let mut prev = s;
                        for j in 1..=n {
                            let t = j as f32 / n as f32;
                            let p = s + (e - s) * t - Vec3::Y * (4.0 * sag * t * (1.0 - t));
                            if let Some(m) = wire(prev, p) {
                                self.wires.push(m);
                            }
                            prev = p;
                        }
                    }
                }
            }
        }
    }

    /// Draws this frame's wires.
    pub fn draw(&self, f: &mut Frame) {
        if let (Some((mesh, mat)), false) = (self.art, self.wires.is_empty()) {
            f.draw_instanced(mesh, mat, &self.wires);
        }
    }
}
