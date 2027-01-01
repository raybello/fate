//! Draws the open world's foliage (FATE-128): the trees, rocks and bushes
//! `fate_world::foliage` places, out to the preset's distances, instanced by
//! species, swaying in the wind in the vertex shader. Placement is the same
//! pure function the simulation uses, and the plants the simulation marked
//! dug away are left out, so what is drawn matches what collides.

use std::collections::BTreeMap;
use std::sync::Arc;

use fate_core::{Mat4, Quat, Vec3, WorldOrigin};
use fate_game::foliage::Foliage;
use fate_render::lod::Dither;
use fate_render::{Frame, GraphicsTable, InstanceGroupId, Renderer, StaticInstance};
use fate_world::foliage::{FoliageCell, FoliageKind, FoliageParams, cell_of, scatter_cell};

use super::impostor_view::{Impostor, Impostors};
use super::showcase::UploadedModel;

/// Most cells kept scattered.
const CELL_CACHE: usize = 2048;

/// One cell ready to draw: each standing instance's species, transform
/// (local, for `origin`), tint, and distance-to-camera key.
struct CellDraw {
    /// The cell's instances as placed (the dear part, a few ms a cell).
    scattered: Arc<Vec<fate_world::foliage::FoliageInstance>>,
    origin: fate_core::IVec3,
    removed: usize,
    density: u32,
    items: Vec<Item>,
    /// Retained GPU instance group for zero-copy interior cell submission.
    gpu_group: Option<InstanceGroupId>,
}

/// A standing instance: its species, transform (local), tint, place (world
/// metres) and, for its impostor card, its yaw and scale.
struct Item {
    species: u16,
    m: Mat4,
    tint: [f32; 3],
    p: Vec3,
    yaw: f32,
    scale: f32,
}

/// A far tree's card this frame.
struct Card {
    impostor: Arc<Impostor>,
    pos: Vec3,
    yaw: f32,
    scale: f32,
    tint: [f32; 3],
    dither: Dither,
}

/// Litter's draw distance, in bush distances.
const LITTER_REACH: f32 = 1.5;

/// New cells scattered per frame at most, nearest first: a cell of 19
/// species samples the generator a few hundred times.
const FOLIAGE_CELLS_PER_FRAME: usize = 2;

/// The open world's foliage, drawn.
pub struct FoliageView {
    /// Each species' model, once loaded.
    models: Vec<Option<UploadedModel>>,
    /// Cells ready to draw, rebuilt only when the origin shifts or a dig
    /// removes something in them.
    cells: BTreeMap<FoliageCell, CellDraw>,
    /// Each tree species' impostor card (FATE-128 noon perf).
    impostors: Impostors,
    /// This frame's boundary-cell draws: per species, transforms, tints and dithers.
    batch: Vec<Vec<(Mat4, [f32; 3], Dither)>>,
    /// This frame's interior-cell retained GPU instance groups.
    active_groups: Vec<InstanceGroupId>,
    /// Presentation-only scatter density multiplier (1 = normal, 5 = stress scene).
    pub density_scale: u32,
    /// This frame's far trees as cards, and the camera they face.
    cards: Vec<Card>,
    eye: Vec3,
    /// Reusable cell sort scratch buffer.
    order: Vec<(f32, FoliageCell)>,
    /// Instances drawn last frame (for the stats).
    pub drawn: usize,
    /// Stray items not drawn (captures' before frames).
    pub hide_litter: bool,
    /// Species not drawn, by id (captures' before frames).
    pub hidden: Vec<String>,
}

impl Default for FoliageView {
    fn default() -> Self {
        let n = FoliageParams::builtin().species.len();
        Self {
            models: (0..n).map(|_| None).collect(),
            cells: BTreeMap::new(),
            impostors: Impostors::new(n),
            batch: vec![Vec::new(); n],
            active_groups: Vec::new(),
            density_scale: 1,
            cards: Vec::new(),
            eye: Vec3::ZERO,
            order: Vec::new(),
            drawn: 0,
            hide_litter: false,
            hidden: Vec::new(),
        }
    }
}

/// A stable 0..1 value per instance, to thin bushes by the preset.
fn keep_value(cell: FoliageCell, i: usize) -> f32 {
    let h = (cell.0 as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (cell.1 as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
        ^ (i as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
    ((h >> 40) as f32) / (1u32 << 24) as f32
}

impl FoliageView {
    /// Loads models and gathers the instances to draw around `eye` (local
    /// coordinates) for this frame.
    pub fn frame(&mut self, r: &mut Renderer, app: &fate_core::App, eye: Vec3) {
        let Some(foliage) = app.world.get_resource::<Foliage>() else {
            return;
        };
        let origin = *app.world.resource::<WorldOrigin>();
        let params = FoliageParams::builtin();
        let mut models_loaded = false;
        for (i, s) in params.species.iter().enumerate() {
            if self.models[i].is_none() {
                self.models[i] = UploadedModel::load(r, &s.model.0);
                if self.models[i].is_some() {
                    models_loaded = true;
                }
            }
        }
        if models_loaded {
            // Re-upload retained GPU groups so newly loaded species appear.
            for c in self.cells.values_mut() {
                if let Some(id) = c.gpu_group.take() {
                    r.remove_instance_group(id);
                }
            }
        }
        let table = GraphicsTable::builtin();
        let preset = table.preset(r.preset());
        let far = preset.foliage_distance_m;
        // Trees past `impostor_m` draw as their cards, dithered across
        // `structure_fade` of it like a structure's far switch.
        let imp_m = preset.impostor_m;
        let imp_from = imp_m * (1.0 - table.structure_fade * 0.5);
        let cards: Vec<Option<Arc<Impostor>>> = params
            .species
            .iter()
            .enumerate()
            .map(|(i, s)| {
                (imp_m > 0.0 && s.kind == FoliageKind::Tree)
                    .then(|| self.impostors.get(r, i, &s.model.0))
                    .flatten()
            })
            .collect();
        let (bush_far, bush_keep) = (preset.bush_distance_m, preset.bush_density);
        // Roadside props (FATE-128) are drawn farther: pylons stand 18 m tall.
        let prop_far = preset.prop_distance_m.max(far);
        // Stray items (FATE-128 world dressing) are small: drawn half again
        // as far as bushes, and never past the plants.
        let litter_far = (bush_far * LITTER_REACH).min(far);
        let at = origin.to_world(eye);
        let at = at.chunk.as_vec3() * fate_core::CHUNK_SIZE + at.local;
        let (a, b) = (
            cell_of(params, at.x - prop_far, at.z - prop_far),
            cell_of(params, at.x + prop_far, at.z + prop_far),
        );
        if self.cells.len() > CELL_CACHE {
            for c in self.cells.values() {
                if let Some(id) = c.gpu_group {
                    r.remove_instance_group(id);
                }
            }
            self.cells.clear();
        }
        for v in &mut self.batch {
            v.clear();
        }
        self.active_groups.clear();
        self.cards.clear();
        self.eye = eye;
        self.drawn = 0;
        let density = self.density_scale.max(1);
        let half = params.cell_m * 0.5;
        let reach = half * core::f32::consts::SQRT_2;
        self.order.clear();
        for cz in a.1..=b.1 {
            for cx in a.0..=b.0 {
                let dx = cx as f32 * params.cell_m + half - at.x;
                let dz = cz as f32 * params.cell_m + half - at.z;
                self.order.push((dx * dx + dz * dz, (cx, cz)));
            }
        }
        self.order
            .sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let mut built = 0;
        for idx in 0..self.order.len() {
            let (d2_cell, (cx, cz)) = self.order[idx];
            {
                let cell = (cx, cz);
                let dc = d2_cell.sqrt();
                if dc - reach > prop_far {
                    continue;
                }
                let removed = foliage.removed.get(&cell).map_or(0, |r| r.len());
                let scattered = match self.cells.get(&cell) {
                    Some(c)
                        if c.origin == origin.0 && c.removed == removed && c.density == density =>
                    {
                        None
                    }
                    Some(c) => Some(c.scattered.clone()),
                    None if built < FOLIAGE_CELLS_PER_FRAME => {
                        built += 1;
                        Some(Arc::new(scatter_cell(&foliage.generator, params, cell)))
                    }
                    None => continue,
                };
                if let Some(list) = scattered {
                    if let Some(old) = self.cells.remove(&cell)
                        && let Some(id) = old.gpu_group
                    {
                        r.remove_instance_group(id);
                    }
                    let mut items = Vec::with_capacity(list.len() * density as usize);
                    for (i, f) in list.iter().enumerate() {
                        if foliage.is_removed(cell, i) {
                            continue;
                        }
                        if params.species[f.species as usize].kind == FoliageKind::Bush
                            && keep_value(cell, i) > bush_keep
                        {
                            continue;
                        }
                        let p = f.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + f.pos.local;
                        // A stable tint per plant: brightness ±12 %, a
                        // little towards yellow or green.
                        let (k1, k2) = (keep_value(cell, i + 7919), keep_value(cell, i + 104_729));
                        let br = 0.88 + 0.24 * k1;
                        let tint = if matches!(
                            params.species[f.species as usize].kind,
                            FoliageKind::Prop | FoliageKind::Litter
                        ) {
                            [1.0; 3]
                        } else {
                            [br * (0.97 + 0.06 * k2), br, br * (1.03 - 0.06 * k2)]
                        };
                        let base_local = origin.to_local(f.pos);
                        let m = Mat4::from_scale_rotation_translation(
                            Vec3::splat(f.scale),
                            Quat::from_rotation_y(f.yaw),
                            base_local,
                        );
                        items.push(Item {
                            species: f.species,
                            m,
                            tint,
                            p,
                            yaw: f.yaw,
                            scale: f.scale,
                        });
                        // Presentation-only extra scatter copies when density_scale > 1.
                        for copy in 1..density {
                            let h_idx = i.wrapping_mul(31).wrapping_add(copy as usize * 1_000_003);
                            let angle = keep_value(cell, h_idx) * core::f32::consts::TAU;
                            let radius = 1.5 + keep_value(cell, h_idx + 17) * 5.5;
                            let off = Vec3::new(angle.cos() * radius, 0.0, angle.sin() * radius);
                            let yaw = f.yaw + keep_value(cell, h_idx + 53) * core::f32::consts::TAU;
                            let sc = f.scale * (0.85 + 0.3 * keep_value(cell, h_idx + 97));
                            let cm = Mat4::from_scale_rotation_translation(
                                Vec3::splat(sc),
                                Quat::from_rotation_y(yaw),
                                base_local + off,
                            );
                            items.push(Item {
                                species: f.species,
                                m: cm,
                                tint,
                                p: p + off,
                                yaw,
                                scale: sc,
                            });
                        }
                    }
                    self.cells.insert(
                        cell,
                        CellDraw {
                            scattered: list,
                            origin: origin.0,
                            removed,
                            density,
                            items,
                            gpu_group: None,
                        },
                    );
                }
                let inside_lim = if imp_m > 0.0 {
                    bush_far.min(far).min(imp_from).min(litter_far)
                } else {
                    bush_far.min(far).min(litter_far)
                };
                let inside = !self.hide_litter && self.hidden.is_empty() && dc + reach < inside_lim;
                if inside {
                    let c = self.cells.get_mut(&cell).expect("cell inserted");
                    if c.gpu_group.is_none() && !c.items.is_empty() {
                        let mut statics = Vec::with_capacity(c.items.len());
                        for it in &c.items {
                            let si = it.species as usize;
                            let Some(model) = &self.models[si] else {
                                continue;
                            };
                            let s = &params.species[si];
                            let Some(draws) = model.draws.get(&s.model.1) else {
                                continue;
                            };
                            for &(mesh, mat) in draws {
                                statics.push(StaticInstance {
                                    mesh,
                                    material: mat,
                                    transform: it.m,
                                    sway_m: s.sway_m,
                                    tint: it.tint,
                                });
                            }
                        }
                        if !statics.is_empty() {
                            c.gpu_group = Some(r.upload_instance_group(&statics));
                        }
                    }
                    if let Some(id) = c.gpu_group {
                        self.active_groups.push(id);
                        self.drawn += c.items.len();
                    }
                } else {
                    let c = &self.cells[&cell];
                    for it in &c.items {
                        let si = it.species as usize;
                        let s = &params.species[si];
                        let kind = s.kind;
                        if (self.hide_litter && kind == FoliageKind::Litter)
                            || (!self.hidden.is_empty() && self.hidden.contains(&s.id))
                        {
                            continue;
                        }
                        let mut dither = Dither::Solid;
                        let d = ((it.p.x - at.x).powi(2) + (it.p.z - at.z).powi(2)).sqrt();
                        // Beyond the plants' distance only props are drawn.
                        let lim = match kind {
                            FoliageKind::Bush => bush_far,
                            FoliageKind::Prop => prop_far,
                            FoliageKind::Litter => litter_far,
                            _ => far,
                        };
                        if d > lim {
                            continue;
                        }
                        if let Some(imp) = &cards[si] {
                            let t = super::impostor_view::switch(d, imp_m, table.structure_fade);
                            if t > 0.0 {
                                self.cards.push(Card {
                                    impostor: imp.clone(),
                                    pos: it.m.w_axis.truncate(),
                                    yaw: it.yaw,
                                    scale: it.scale,
                                    tint: it.tint,
                                    dither: if t < 1.0 {
                                        Dither::In(t)
                                    } else {
                                        Dither::Solid
                                    },
                                });
                                self.drawn += 1;
                                if t >= 1.0 {
                                    continue;
                                }
                                dither = Dither::Out(t);
                            }
                        }
                        self.batch[si].push((it.m, it.tint, dither));
                        self.drawn += 1;
                    }
                }
            }
        }
    }

    /// Draws this frame's instances.
    pub fn draw(&self, f: &mut Frame) {
        for &id in &self.active_groups {
            f.draw_instance_group(id);
        }
        let params = FoliageParams::builtin();
        for (si, transforms) in self.batch.iter().enumerate() {
            let Some(model) = &self.models[si] else {
                continue;
            };
            let s = &params.species[si];
            let Some(draws) = model.draws.get(&s.model.1) else {
                continue;
            };
            // Bushes bend under vehicles; trees and props do not.
            let pressable = s.kind == FoliageKind::Bush;
            for (t, tint, dither) in transforms {
                for (mesh, mat) in draws {
                    if pressable {
                        f.draw_pressable_foliage(*mesh, *mat, *t, s.sway_m, *tint, *dither);
                    } else {
                        f.draw_foliage_dithered(*mesh, *mat, *t, s.sway_m, *tint, *dither);
                    }
                }
            }
        }
        for c in &self.cards {
            c.impostor
                .draw(f, c.pos, c.yaw, c.scale, self.eye, c.tint, c.dither);
        }
    }
}

/// Grass cells built per frame at most (each about 300 generator samples,
/// 2 to 3 ms).
const GRASS_CELLS_PER_FRAME: usize = 1;

/// Tufts smaller than this many pixels on screen are skipped.
const GRASS_MIN_PX: f32 = 3.0;

/// The open world's grass (FATE-128), the client's alone: tufts of crossed
/// blades near the camera, on grass ground and off the roads, thinned and
/// faded by the preset, swaying in the wind, gone where a dig reached.
#[derive(Default)]
pub struct GrassView {
    mesh: Option<fate_render::MeshId>,
    materials: [Option<fate_render::MaterialId>; 3],
    cells: BTreeMap<FoliageCell, Arc<Vec<fate_world::foliage::GrassTuft>>>,
    edits_seen: usize,
    batch: [Vec<Mat4>; 3],
    /// Tufts drawn last frame.
    pub drawn: usize,
}

/// A tuft: nine thin blades, 1 m tall, leaning out from a small clump, each
/// with both faces (so no back face goes dark) and normals up, so it lights
/// like the ground under it.
fn tuft_mesh() -> fate_world::MeshData {
    let mut m = fate_world::MeshData::default();
    for k in 0..9u32 {
        let a = k as f32 * 2.399_963; // the golden angle, so the blades spread
        let r = 0.04 + 0.11 * ((k * 7) % 9) as f32 / 9.0;
        let (c, s) = (a.cos(), a.sin());
        let root = [c * r, 0.0, s * r];
        let lean = 0.18 + 0.1 * ((k * 5) % 9) as f32 / 9.0;
        let tip = [
            c * (r + lean),
            0.75 + 0.25 * ((k * 4) % 9) as f32 / 9.0,
            s * (r + lean),
        ];
        // The blade's width runs across the lean.
        let (wx, wz) = (-s * 0.035, c * 0.035);
        let base = m.positions.len() as u32;
        for (p, u, v) in [
            ([root[0] - wx, 0.0, root[2] - wz], 0.0, 1.0),
            ([root[0] + wx, 0.0, root[2] + wz], 1.0, 1.0),
            (tip, 0.5, 0.0),
        ] {
            m.positions.push(p);
            m.normals.push([0.0, 1.0, 0.0]);
            m.uvs.push([u, v]);
        }
        m.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 1]);
    }
    m
}

impl GrassView {
    /// Builds the cells near `eye` (local) and gathers this frame's tufts.
    pub fn frame(&mut self, r: &mut Renderer, app: &fate_core::App, eye: Vec3) {
        let Some(foliage) = app.world.get_resource::<Foliage>() else {
            return;
        };
        let preset = GraphicsTable::builtin().preset(r.preset());
        let (far, density) = (preset.grass_distance_m, preset.grass_density);
        for b in &mut self.batch {
            b.clear();
        }
        self.drawn = 0;
        if far <= 0.0 || density <= 0.0 {
            return;
        }
        let gp = &FoliageParams::builtin().grass;
        if self.mesh.is_none() {
            self.mesh = Some(r.upload_mesh(&tuft_mesh()));
            for (slot, c) in self
                .materials
                .iter_mut()
                .zip([gp.plains, gp.hills, gp.mesa])
            {
                let mut m = fate_render::MaterialDesc::solid([c.0, c.1, c.2]);
                m.roughness = 0.9;
                *slot = Some(r.upload_material(&m));
            }
        }
        // New edits: the cells they touch are placed again.
        let edits: &[fate_world::Edit] = app
            .world
            .get_resource::<fate_game::terrain::Terrain>()
            .map_or(&[], |t| &t.world.edits);
        for e in &edits[self.edits_seen.min(edits.len())..] {
            let at = e.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + e.pos.local;
            let ext = e.half_extent();
            let (x0, z0) = ((at.x - ext.x) / gp.cell_m, (at.z - ext.z) / gp.cell_m);
            let (x1, z1) = ((at.x + ext.x) / gp.cell_m, (at.z + ext.z) / gp.cell_m);
            for cz in z0.floor() as i64..=z1.floor() as i64 {
                for cx in x0.floor() as i64..=x1.floor() as i64 {
                    self.cells.remove(&(cx, cz));
                }
            }
        }
        self.edits_seen = edits.len();
        let origin = *app.world.resource::<WorldOrigin>();
        let at = origin.to_world(eye);
        let at = at.chunk.as_vec3() * fate_core::CHUNK_SIZE + at.local;
        let cell = |v: f32| (v / gp.cell_m).floor() as i64;
        // Pixels per metre at 1 m for the default 60 degree view.
        let px_per_m = r.size().1 as f32 / (2.0 * 30f32.to_radians().tan());
        let mut built = 0;
        for cz in cell(at.z - far)..=cell(at.z + far) {
            for cx in cell(at.x - far)..=cell(at.x + far) {
                let key = (cx, cz);
                if let std::collections::btree_map::Entry::Vacant(slot) = self.cells.entry(key) {
                    if built >= GRASS_CELLS_PER_FRAME {
                        continue;
                    }
                    built += 1;
                    let tufts = fate_world::foliage::grass_cell(&foliage.generator, gp, key, edits);
                    slot.insert(Arc::new(tufts));
                }
                let far2 = far * far;
                for (i, t) in self.cells[&key].iter().enumerate() {
                    let dx = t.pos.x - at.x;
                    let dz = t.pos.z - at.z;
                    let d2 = dx * dx + dz * dz;
                    if d2 > far2 || keep_value(key, i) > density {
                        continue;
                    }
                    // Fade out over the last 30 % by shrinking.
                    let d = d2.sqrt();
                    let fade = 1.0 - fate_world::noise::smoothstep(far * 0.7, far, d);
                    let h = t.height * fade;
                    // A tuft shrunk under `GRASS_MIN_PX` on screen is not drawn
                    // (FATE-128 noon perf).
                    if h * px_per_m < GRASS_MIN_PX * d.max(1.0) {
                        continue;
                    }
                    let local = origin.to_local(fate_core::WorldPos::new(
                        fate_world::voxel::I64Vec3::ZERO,
                        t.pos,
                    ));
                    self.batch[t.colour as usize].push(Mat4::from_scale_rotation_translation(
                        Vec3::new(h, h, h),
                        Quat::from_rotation_y(t.yaw),
                        local,
                    ));
                    self.drawn += 1;
                }
            }
        }
        if self.cells.len() > CELL_CACHE {
            self.cells.clear();
        }
    }

    /// Draws this frame's tufts.
    pub fn draw(&self, f: &mut Frame) {
        let Some(mesh) = self.mesh else {
            return;
        };
        let sway = FoliageParams::builtin().grass.sway_m;
        for (k, transforms) in self.batch.iter().enumerate() {
            let Some(mat) = self.materials[k] else {
                continue;
            };
            for t in transforms {
                f.draw_pressable_foliage(mesh, mat, *t, sway, [1.0; 3], Dither::Solid);
            }
        }
    }
}

/// The circles every vehicle presses into the grass and bushes this frame
/// (FATE-128 motion): one per wheel, of its rolling radius times
/// `wheel_scale`, and one for the body between the wheels, of half the
/// track times `body_scale` (`MotionParams::BUILTIN`). Local coordinates.
pub fn vehicle_pressers(app: &fate_core::App) -> Vec<fate_render::press::Presser> {
    use fate_render::press::{MotionParams, Presser};
    let p = &MotionParams::builtin().press;
    let mut out = Vec::new();
    let Some(vs) = app.world.get_resource::<fate_game::vehicle::Vehicles>() else {
        return out;
    };
    for v in &vs.0 {
        let mut wheels: Vec<(Vec3, bool)> = Vec::new();
        for w in &v.assembly.wheels {
            let Some(t) = v
                .parts
                .get(w.part)
                .and_then(|e| app.world.get::<fate_core::Transform>(*e))
            else {
                continue;
            };
            out.push(Presser {
                pos: t.pos - Vec3::Y * w.radius,
                radius: w.radius * p.wheel_scale,
                trail: true,
            });
            wheels.push((t.pos, w.left));
        }
        if wheels.len() < 2 {
            continue;
        }
        let n = wheels.len() as f32;
        let centre = wheels.iter().map(|w| w.0).sum::<Vec3>() / n;
        let side = |left: bool| {
            let s: Vec<Vec3> = wheels.iter().filter(|w| w.1 == left).map(|w| w.0).collect();
            (!s.is_empty()).then(|| s.iter().sum::<Vec3>() / s.len() as f32)
        };
        if let (Some(l), Some(r)) = (side(true), side(false)) {
            out.push(Presser {
                pos: centre,
                radius: 0.5 * (l - r).length() * p.body_scale,
                trail: false,
            });
        }
    }
    out
}
