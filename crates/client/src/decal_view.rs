//! Ground decals in the open world (FATE-161): faded lane paint, cracks,
//! potholes, oil stains and skid marks on the roads, and scorch marks at the
//! wrecks, outposts and points of interest, from the world seed
//! (`fate_world::ground_decals`, tuned in `data/ground_decals.ron`).
//!
//! Each frame the view gathers the decal cells around the camera, nearest
//! first, up to the preset's draw distance and budget, and hands them to the
//! renderer as one instanced draw that fades them out over the last quarter
//! of the distance. Presentation only: nothing reaches the simulation.

use fate_core::{Mat4, Vec2, Vec3, WorldOrigin, WorldPos};
use fate_game::foliage::Foliage;
use fate_render::{Frame, GroundDecalDraw, PresetId, Renderer};
use fate_world::ground_decals::{DecalLayout, GroundDecal, GroundDecalParams, cell_of, layout};
use fate_world::voxel::I64Vec3;
use std::sync::Arc;

/// The decals and what was drawn.
#[derive(Default)]
pub struct DecalView {
    /// The world's layout, once it is known.
    layout: Option<(u64, Arc<DecalLayout>)>,
    /// This frame's decals.
    draws: Vec<GroundDecalDraw>,
    /// Fade distance this frame, m.
    fade_m: f32,
    /// Turned off (`--no-decals`, `decals=off`, captures' before frames).
    pub hidden: bool,
    /// Decals drawn last frame.
    pub drawn: usize,
    /// Cells gathered last frame.
    pub cells: usize,
}

/// The quad's transform for `d`: x along its length, z across, y up, on the
/// plane of the surface under it, `lift` above it, at `centre` (local).
pub fn transform(d: &GroundDecal, centre: Vec3, lift: f32) -> Mat4 {
    let along = Vec3::new(d.dir.x, d.grade, d.dir.y) * d.length;
    let across = Vec3::new(-d.dir.y, d.cross, d.dir.x) * d.width;
    let up = across.cross(along).normalize_or(Vec3::Y);
    Mat4::from_cols(
        along.extend(0.0),
        up.extend(0.0),
        across.extend(0.0),
        (centre + up * lift).extend(1.0),
    )
}

fn preset_index(p: PresetId) -> usize {
    match p {
        PresetId::Low => 0,
        PresetId::Medium => 1,
        PresetId::High => 2,
    }
}

impl DecalView {
    /// Gathers the decals to draw around `eye` (local).
    pub fn frame(&mut self, r: &Renderer, app: &fate_core::App, eye: Vec3) {
        self.draws.clear();
        self.drawn = 0;
        self.cells = 0;
        let Some(foliage) = app.world.get_resource::<Foliage>() else {
            return;
        };
        if self.hidden {
            return;
        }
        let g = &foliage.generator;
        if self.layout.as_ref().is_none_or(|(s, _)| *s != g.seed) {
            let _p = fate_core::prof::span("ground decal layout");
            self.layout = Some((g.seed, layout(g)));
        }
        let Some((_, l)) = &self.layout else { return };
        if l.is_empty() {
            return;
        }
        let p = GroundDecalParams::builtin();
        let k = preset_index(r.preset());
        let (far, budget) = (p.distance_m[k], p.max[k] as usize);
        self.fade_m = far;
        let origin = *app.world.resource::<WorldOrigin>();
        let at = origin.to_world(eye);
        let at = at.chunk.as_vec3() * fate_core::CHUNK_SIZE + at.local;
        // The cells whose nearest point is within reach, nearest first.
        let (cx, cz) = cell_of(p, at.x, at.z);
        let reach = (far / p.cell_m).ceil() as i32 + 1;
        // Found in (x, z) order; sorted by distance, then that order, as one
        // u64 key (a distance's bits order like the distance: it is not
        // negative), so the web build reuses the `u64` sort it already has.
        let mut cells: Vec<(i32, i32)> = Vec::new();
        let mut order: Vec<u64> = Vec::new();
        for dx in -reach..=reach {
            for dz in -reach..=reach {
                let c = (cx + dx, cz + dz);
                if !l.cells.contains_key(&c) {
                    continue;
                }
                let lo = (c.0 as f32 * p.cell_m, c.1 as f32 * p.cell_m);
                let nx = at.x.clamp(lo.0, lo.0 + p.cell_m) - at.x;
                let nz = at.z.clamp(lo.1, lo.1 + p.cell_m) - at.z;
                let d = (nx * nx + nz * nz).sqrt();
                if d <= far {
                    order.push(u64::from(d.to_bits()) << 32 | cells.len() as u64);
                    cells.push(c);
                }
            }
        }
        order.sort();
        let local = |v: Vec3| origin.to_local(WorldPos::new(I64Vec3::ZERO, v));
        'cells: for c in order.iter().map(|k| cells[(*k as u32) as usize]) {
            self.cells += 1;
            for d in &l.cells[&c] {
                if self.draws.len() >= budget {
                    break 'cells;
                }
                let flat = Vec2::new(d.centre.x - at.x, d.centre.z - at.z).length();
                if flat > far + d.length {
                    continue;
                }
                self.draws.push(GroundDecalDraw {
                    transform: transform(d, local(d.centre), p.lift_m),
                    kind: d.kind as u8,
                    seed: d.seed,
                    alpha: d.alpha,
                });
            }
        }
        self.drawn = self.draws.len();
    }

    /// Queues this frame's decals.
    pub fn draw(&self, f: &mut Frame) {
        if !self.draws.is_empty() {
            f.draw_ground_decals(self.draws.iter().copied(), self.fade_m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_world::ground_decals::GroundDecalKind;

    #[test]
    fn the_quad_lies_on_the_decal_plane() {
        let d = GroundDecal {
            kind: GroundDecalKind::Oil,
            centre: Vec3::new(10.0, 5.0, -3.0),
            dir: Vec2::new(0.6, 0.8),
            length: 4.0,
            width: 2.0,
            grade: 0.1,
            cross: -0.05,
            alpha: 1.0,
            seed: 1,
        };
        let m = transform(&d, d.centre, 0.0);
        // The far end of its length rises by half the length times the grade.
        let end = m.transform_point3(Vec3::new(0.5, 0.0, 0.0));
        assert!((end.y - (5.0 + 2.0 * 0.1)).abs() < 1e-5);
        assert!((Vec2::new(end.x - 10.0, end.z + 3.0) - d.dir * 2.0).length() < 1e-5);
        // Across, to its left: it falls by half the width times `cross`.
        let side = m.transform_point3(Vec3::new(0.0, 0.0, 0.5));
        assert!((side.y - (5.0 - 0.05)).abs() < 1e-5);
        // Up is up.
        assert!(m.y_axis.y > 0.99);
    }
}
