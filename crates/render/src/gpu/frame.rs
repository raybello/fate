//! One frame: culling and batching, uploads, then the passes.
//!
//! ```text
//! shadow cascades (depth) ─┐
//!                          ├─> scene (HDR, MSAA): terrain, meshes, sky, particles
//!                          │     └─> bloom: prefilter, down ×n, up ×n
//!                          │           └─> tone map (ACES) -> LDR
//!                          │                 └─> post slot (registered effects)
//!                          │                       └─> present (FXAA) + overlay
//! ```

use fate_core::{Mat4, Vec3};

use super::{Globals, MeshKind, Renderer, Stream};
use crate::cascades;
use crate::culling::Frustum;
use crate::particles::FeedMode;
use crate::{Frame, InstanceRaw, MeshId, TerrainInstanceRaw, TreadInstanceRaw, lod};

/// One draw before culling: mesh, texture slot, double-sided, LOD and
/// instance.
type Draw<T> = (MeshId, u32, bool, u8, T);

/// A run of instances sharing mesh, LOD and texture.
#[derive(Copy, Clone, Debug)]
struct Batch {
    mesh: MeshId,
    tex: u32,
    double: bool,
    lod: u8,
    first: u32,
    count: u32,
}

/// Transforms point `p` by a column-major 4x4 matrix without copying into Mat4.
#[inline]
fn mul_point3(m: &[[f32; 4]; 4], p: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
        m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
        m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
    )
}

/// Instances visible through `frustum`, appended to `out` and grouped.
/// `draws` must be sorted by (double-sided, texture, mesh, LOD).
/// The light buffer a far cascade pass draws with: past the four the
/// cascades sample, since the map being drawn is not the one sampled.
const FAR_LIGHT: usize = 4;

fn batch<T: Copy>(
    draws: &[Draw<T>],
    model: impl Fn(&T) -> &[[f32; 4]; 4],
    meshes: &[Option<super::GpuMesh>],
    frustum: &Frustum,
    out: &mut Vec<T>,
) -> (Vec<Batch>, u32) {
    let mut batches: Vec<Batch> = Vec::with_capacity(64);
    let mut culled = 0;
    for (mesh, tex, double, lod, raw) in draws {
        let Some(Some(gm)) = meshes.get(mesh.0 as usize) else {
            continue;
        };
        let c = mul_point3(model(raw), gm.centre);
        if !frustum.sphere(c, gm.radius) {
            culled += 1;
            continue;
        }
        let first = out.len() as u32;
        out.push(*raw);
        match batches.last_mut() {
            Some(b)
                if b.mesh == *mesh
                    && b.lod == *lod
                    && b.tex == *tex
                    && b.first + b.count == first =>
            {
                b.count += 1;
            }
            _ => batches.push(Batch {
                mesh: *mesh,
                tex: *tex,
                double: *double,
                lod: *lod,
                first,
                count: 1,
            }),
        }
    }
    (batches, culled)
}

fn inst_model(i: &InstanceRaw) -> Mat4 {
    Mat4::from_cols_array_2d(&i.model)
}

#[inline]
fn inst_cols(i: &InstanceRaw) -> &[[f32; 4]; 4] {
    &i.model
}

#[inline]
fn terrain_cols(i: &TerrainInstanceRaw) -> &[[f32; 4]; 4] {
    &i.model
}

/// A tread draw's instance (FATE-135): the loop is a stadium in the plane
/// of the mesh's longer horizontal axis (or `t.axis`) and +Y, from its
/// bounds: end radius half the height, straight runs the rest of the
/// length.
fn tread_instance(base: InstanceRaw, t: &crate::Tread, min: Vec3, max: Vec3) -> TreadInstanceRaw {
    let size = max - min;
    let axis = t.axis.unwrap_or(if size.x > size.z { 0 } else { 2 });
    let length = if axis == 0 { size.x } else { size.z };
    let r = 0.5 * size.y;
    let half_run = (0.5 * length - r).max(0.0);
    let c = 0.5 * (min + max);
    TreadInstanceRaw {
        base,
        tread: [t.scroll_m, t.pitch_m, t.groove, t.flatten],
        shape: [f32::from(axis), half_run, r, t.plate],
        centre: [c.x, c.y, c.z, 0.0],
    }
}

impl Renderer {
    fn fullscreen_bind(
        &self,
        slot: usize,
        src: &wgpu::TextureView,
        src2: &wgpu::TextureView,
        params: [[f32; 4]; 4],
    ) -> wgpu::BindGroup {
        self.fullscreen_bind4(slot, src, src2, src2, src2, params)
    }

    fn fullscreen_bind4(
        &self,
        slot: usize,
        src: &wgpu::TextureView,
        src2: &wgpu::TextureView,
        src3: &wgpu::TextureView,
        src4: &wgpu::TextureView,
        params: [[f32; 4]; 4],
    ) -> wgpu::BindGroup {
        let buf = &self.post_bufs[slot.min(self.post_bufs.len() - 1)];
        self.queue
            .write_buffer(buf, 0, bytemuck::cast_slice(&params));
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fullscreen"),
            layout: &self.layouts.fullscreen,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.linear_clamp),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(src2),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(src3),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(src4),
                },
            ],
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn fullscreen(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        label: &'static str,
        pipeline: &wgpu::RenderPipeline,
        bind: &wgpu::BindGroup,
        target: &wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
        draws: &mut u32,
    ) {
        let ts = self.timer.as_mut().and_then(|t| t.pass(label));
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: ts,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
        *draws += 1;
    }

    pub(super) fn encode(&mut self, f: &Frame, target: &wgpu::TextureView) -> wgpu::CommandBuffer {
        let (w, h) = self.size();
        let aspect = w as f32 / h as f32;
        let cam = f.camera;
        let view_proj = cam.view_proj(aspect);
        let fwd = (cam.target - cam.eye).normalize_or(Vec3::NEG_Z);
        let right = fwd.cross(cam.up).normalize_or(Vec3::X);
        let up = right.cross(fwd);
        let l = self.lighting.weathered(&self.weather);
        let sun = l.sun_dir.normalize_or(Vec3::Y);
        let eff = self.eff;
        // No shadows from a sun at or below the horizon.
        let n_casc = if sun.y > 0.0 { eff.cascades } else { 0 };
        let table = fate_core::visual::GraphicsTable::builtin();
        let mut casc = cascades::fit(
            &cam,
            aspect,
            sun,
            eff.shadow_distance,
            n_casc.max(1),
            table.cascade_lambda,
            self.shadow.size,
        );
        // FATE-128 noon perf: with two or more cascades the farthest draws
        // into `shadow_far_scale` of the map's side (snapped to its own,
        // larger texels), and its map is kept while it still covers the
        // view and the sun has not moved; the next one is drawn into a
        // spare layer over two frames (`cascades::far_step`).
        let mut shadow_scale = [1.0f32; 4];
        let mut shadow_layers = [0.0, 1.0, 2.0, 3.0f32];
        let mut far_draw = None;
        if n_casc >= 2 {
            let fi = n_casc as usize - 1;
            let s = table.shadow_far_scale;
            let far_size = ((self.shadow.size as f32 * s) as u32).max(1);
            let fit = cascades::fit(
                &cam,
                aspect,
                sun,
                eff.shadow_distance,
                n_casc,
                table.cascade_lambda,
                far_size,
            )[fi];
            shadow_scale[fi] = far_size as f32 / self.shadow.size as f32;
            let (shown, layer, draw) = cascades::far_step(
                &mut self.far_shadow,
                fit,
                sun,
                n_casc,
                self.shadow.size,
                table.shadow_far_every,
                table.shadow_far_parts,
            );
            casc[fi] = shown;
            shadow_layers[fi] = layer as f32;
            far_draw = draw;
        } else {
            self.far_shadow = None;
        }
        if let Some(t) = &mut self.timer {
            t.begin_frame();
        }

        // Single per-frame staging buffer: collect all uniform & instance uploads
        // into `staging_cpu`, upload once with a single `queue.write_buffer`, and
        // copy into destination buffers on the command encoder.
        #[derive(Copy, Clone)]
        enum StageDst {
            Dent,
            Instances,
            TreadInstances,
            TerrainInstances,
            WaterInstances,
            GroundDecalInstances,
            Rects,
            Decals,
            Light(usize),
            Globals,
        }
        self.staging_cpu.clear();
        let mut stage_copies: Vec<(StageDst, u64, u64)> = Vec::with_capacity(14);
        let push_stage = |buf: &mut Vec<u8>,
                          copies: &mut Vec<(StageDst, u64, u64)>,
                          dst: StageDst,
                          bytes: &[u8]| {
            if bytes.is_empty() {
                return;
            }
            // Align offset and length to wgpu::COPY_BUFFER_ALIGNMENT (4 bytes).
            let off = buf.len().div_ceil(4) * 4;
            buf.resize(off, 0);
            buf.extend_from_slice(bytes);
            let len = bytes.len().div_ceil(4) * 4;
            buf.resize(off + len, 0);
            copies.push((dst, off as u64, len as u64));
        };

        // Panel dents (FATE-31): the header, then this frame's slots.
        {
            self.dent_scratch.clear();
            self.dent_scratch.push([
                table.dent_radius_m,
                table.dent_max_m,
                table.dent_occlusion,
                0.0,
            ]);
            // The loading primer that streamed-in models fade from (FATE-119).
            let [pr, pg, pb] = table.loading_primer;
            self.dent_scratch.push([pr, pg, pb, 0.0]);
            self.dent_scratch.extend(f.dents.iter().flatten().copied());
            push_stage(
                &mut self.staging_cpu,
                &mut stage_copies,
                StageDst::Dent,
                bytemuck::cast_slice(&self.dent_scratch),
            );
        }
        // Ensure dense dent meshes exist for any dented part drawn near.
        for (gid, root, parts, tags, ..) in &f.groups {
            let Some(g) = self.groups.get(gid.0 as usize) else {
                continue;
            };
            if lod::use_merged(
                cam.eye,
                root.w_axis.truncate(),
                eff.lod_distance,
                parts.len(),
                g.parts.len(),
            ) {
                continue;
            }
            let need: Vec<usize> = tags
                .iter()
                .enumerate()
                .filter_map(|(k, &tag)| {
                    (tag > 0.0 && g.dense.get(k).copied().flatten().is_none()).then_some(k)
                })
                .collect();
            for k in need {
                self.ensure_part_dent_mesh(*gid, k);
            }
        }
        let use_gpu_cull = self.culler.as_ref().is_some_and(|c| c.enabled);
        let lod_view = self.model_lods.then(|| {
            let lods = fate_core::lods::ModelLods::builtin();
            lod::LodView::new(cam.fov_y, h, eff.lod_scale, lods)
        });
        let clear_m = lod_view.map_or(0.0, |v| v.clear_m);

        // Expand part groups into draws (per part when near, merged when far).
        let mut draws: Vec<Draw<InstanceRaw>> = Vec::with_capacity(f.draws.len());
        let mut merged_groups = 0;
        for (gid, root, parts, tags, fade, cut) in &f.groups {
            let Some(g) = self.groups.get(gid.0 as usize) else {
                continue;
            };
            if lod::use_merged(
                cam.eye,
                root.w_axis.truncate(),
                eff.lod_distance,
                parts.len(),
                g.parts.len(),
            ) {
                merged_groups += 1;
                for (mesh, tex) in &g.merged {
                    draws.push((
                        *mesh,
                        *tex,
                        true,
                        0,
                        InstanceRaw {
                            model: root.to_cols_array_2d(),
                            albedo: [1.0, 1.0, 1.0, f32::from(u8::from(*cut))],
                            params: [g.roughness, g.metallic, 0.0, 0.0],
                            emissive: [0.0, 0.0, 0.0, *fade],
                        },
                    ));
                }
            } else {
                for (k, ((mesh, mat), t)) in g.parts.iter().zip(parts).enumerate() {
                    let (tex, mut raw) = f.instance(*mat, *t);
                    let tag = tags.get(k).copied().unwrap_or(0.0);
                    raw.params[3] = tag;
                    raw.emissive[3] = *fade;
                    raw.albedo[3] = f32::from(u8::from(*cut));
                    // A dented part draws its denser copy.
                    let mesh = match g.dense.get(k).copied().flatten() {
                        Some(d) if tag > 0.0 => d,
                        _ => *mesh,
                    };
                    draws.push((mesh, tex, false, 0, raw));
                }
            }
        }
        draws.extend(f.draws.iter().map(|(m, t, r)| (*m, *t, false, 0, *r)));
        // When GPU culling is inactive (WebGL2 or toggled off), expand retained
        // static instance groups onto the CPU path so rendering stays identical.
        if !use_gpu_cull {
            for &gid in &f.instance_groups {
                let Some(Some(rg)) = self.retained_groups.get(gid.0 as usize) else {
                    continue;
                };
                for inst in &rg.instances {
                    let (tex, mut raw) = f.instance(inst.material, inst.transform);
                    raw.params[3] = if inst.sway_m > 0.0 {
                        -inst.sway_m.max(1e-3)
                    } else {
                        0.0
                    };
                    for (a, t) in raw.albedo.iter_mut().zip(inst.tint) {
                        *a *= t;
                    }
                    draws.push((inst.mesh, tex, false, 0, raw));
                }
            }
        }

        // Partition see-through draws (FATE-158, own vehicle) from opaque draws.
        // When GPU culling is on, all opaque draws go straight to the compute
        // pass with zero CPU LOD selection, sorting, or frustum culling.
        let (mut cut_draws, mut opaque_draws): (Vec<_>, Vec<_>) =
            draws.into_iter().partition(|d| d.4.albedo[3] > 0.5);

        let mut gpu_dynamic: Vec<(MeshId, u32, bool, InstanceRaw)> = Vec::new();
        if use_gpu_cull {
            gpu_dynamic.reserve(opaque_draws.len());
            for (mesh, tex, _, _, raw) in opaque_draws.drain(..) {
                if let Some(Some(gm)) = self.meshes.get(mesh.0 as usize) {
                    let double = gm.kind == MeshKind::Lit { double_sided: true };
                    gpu_dynamic.push((mesh, tex, double, raw));
                }
            }
        }

        // Each model mesh at the LOD its size on screen asks for (FATE-127),
        // a switch dithered across `fade_s`. The shadow passes draw the
        // level going out, so a mesh never shadows itself with a
        // different shape.
        let lods = fate_core::lods::ModelLods::builtin();
        let lod_view = self
            .model_lods
            .then(|| lod::LodView::new(cam.fov_y, h, eff.lod_scale, lods));
        let lod_step = if lods.fade_s > 0.0 {
            (self.time - self.lod_time) / lods.fade_s
        } else {
            f32::INFINITY
        };
        self.lod_time = self.time;
        self.lod_memory.begin();
        let memory = &mut self.lod_memory;
        let mut level = |mesh: MeshId, gm: &super::GpuMesh, model: Mat4| -> lod::Fade {
            let Some(view) = lod_view.filter(|_| !gm.lods.is_empty()) else {
                return lod::Fade {
                    level: 0,
                    from: None,
                };
            };
            let d = (model.transform_point3(gm.centre).distance(cam.eye) - gm.radius).max(0.0);
            memory.next(mesh, lod_step, |last| lod::select(last, &gm.lods, d, &view))
        };
        let mut fades = Vec::with_capacity(opaque_draws.len());
        for d in &mut opaque_draws {
            let mut from = None;
            if let Some(Some(gm)) = self.meshes.get(d.0.0 as usize) {
                d.2 = gm.kind == MeshKind::Lit { double_sided: true };
                let f = level(d.0, gm, inst_model(&d.4));
                d.3 = f.level;
                from = f.from;
            }
            fades.push(from);
        }
        for d in &mut cut_draws {
            if let Some(Some(gm)) = self.meshes.get(d.0.0 as usize) {
                d.2 = gm.kind == MeshKind::Lit { double_sided: true };
                let f = level(d.0, gm, inst_model(&d.4));
                d.3 = f.level;
            }
        }
        // Placed structures (FATE-128) and LOD fade dithering on the CPU path
        // (GPU path handles culling and far structures in cull.wgsl).
        if !use_gpu_cull {
            let mut out = Vec::with_capacity(opaque_draws.len());
            for (d, from) in opaque_draws.drain(..).zip(fades) {
                let far = lod_view.filter(|_| self.far_structures).and_then(|view| {
                    let gm = self.meshes.get(d.0.0 as usize)?.as_ref()?;
                    let i = gm.lods.iter().position(|l| l.far)?;
                    Some((view, gm, i as u8 + 1))
                });
                let mut levels = lod::Fade { level: d.3, from }.draws();
                if let Some((view, gm, far_level)) = far {
                    let model = inst_model(&d.4);
                    let dist =
                        (model.transform_point3(gm.centre).distance(cam.eye) - gm.radius).max(0.0);
                    let dev = gm.lods[usize::from(far_level) - 1].deviation_m;
                    let fv = lod::FarView {
                        far_m: eff.far.far_m.max(dev * view.clear_m),
                        ..eff.far
                    };
                    let fd = lod::far_draws(d.3, far_level, dist, &fv);
                    if fd != [(d.3, lod::Dither::Solid)] {
                        levels = fd;
                    }
                }
                if levels.len() == 2 && far.is_none() && d.4.emissive[3] != 0.0 {
                    levels = vec![(d.3, lod::Dither::Solid)];
                }
                for (level, dither) in levels {
                    let mut nd = d;
                    nd.3 = level;
                    if let Some(w) = dither.encode() {
                        nd.4.emissive[3] = w;
                    }
                    out.push(nd);
                }
            }
            opaque_draws = out;
        }
        // Within a batch, instances run front to back (FATE-128 noon perf),
        // so the depth test rejects what is hidden before it is shaded.
        let eye = cam.eye;
        let near_first = |m: Mat4| m.w_axis.truncate().distance_squared(eye).to_bits();
        opaque_draws.sort_by_cached_key(|d| (d.2, d.1, d.0, d.3, near_first(inst_model(&d.4))));
        cut_draws.sort_by_cached_key(|d| (d.2, d.1, d.0, d.3, near_first(inst_model(&d.4))));
        // Treads (FATE-135): their own instances for the main pass, the
        // loop from each mesh's bounds; in the shadow passes they are
        // ordinary lit meshes.
        let mut treads: Vec<Draw<TreadInstanceRaw>> = Vec::new();
        // A structure crossing to its far version shadows once, as the
        // version going out.
        let mut shadow_draws: Vec<_> = opaque_draws
            .iter()
            .chain(cut_draws.iter())
            .filter(|d| d.4.emissive[3] > -2.0)
            .copied()
            .collect();
        for (mesh, tex, raw, t) in &f.treads {
            let Some(Some(gm)) = self.meshes.get(mesh.0 as usize) else {
                continue;
            };
            let l = level(*mesh, gm, inst_model(raw)).level;
            treads.push((
                *mesh,
                *tex,
                false,
                l,
                tread_instance(*raw, t, gm.min, gm.max),
            ));
            shadow_draws.push((*mesh, *tex, false, l, *raw));
        }
        if treads.len() > 1 {
            treads.sort_by_key(|d| (d.1, d.0, d.3));
        }
        // `shadow_draws` starts from sorted `opaque_draws`, so it only needs
        // re-sorting when `cut_draws` or treads were appended.
        if !treads.is_empty() || !cut_draws.is_empty() {
            shadow_draws.sort_by_key(|d| (d.2, d.1, d.0, d.3));
        }
        let draws = opaque_draws;
        let terrain: Vec<Draw<TerrainInstanceRaw>> = f
            .terrain
            .iter()
            .map(|(m, r)| (*m, 0, false, 0, *r))
            .collect();
        // Each chunk is its own mesh, so they go front to back too. Past
        // `terrain_coarse_m` a chunk with a coarser level draws it (FATE-128
        // noon perf), in the shadow passes as well.
        let coarse_m = table.terrain_coarse_m;
        let mut keyed: Vec<_> = terrain
            .into_iter()
            .map(|mut d| {
                let gm = self.meshes.get(d.0.0 as usize).and_then(|m| m.as_ref());
                let c = gm.map_or(Vec3::ZERO, |gm| {
                    Mat4::from_cols_array_2d(terrain_cols(&d.4)).transform_point3(gm.centre)
                });
                let dist = c.distance(eye) - gm.map_or(0.0, |gm| gm.radius);
                if coarse_m > 0.0 && dist > coarse_m && gm.is_some_and(|gm| !gm.lods.is_empty()) {
                    d.3 = 1;
                }
                ((c.distance_squared(eye).to_bits(), d.0), d)
            })
            .collect();
        keyed.sort_by_key(|(k, _)| *k);
        let terrain: Vec<_> = keyed.into_iter().map(|(_, d)| d).collect();

        // Main pass and per-cascade instance lists, in one buffer each.
        let main_frustum = Frustum::from_view_proj(view_proj);
        self.inst_scratch.clear();
        self.tinst_scratch.clear();
        let (main_b, culled) = batch(
            &draws,
            inst_cols,
            &self.meshes,
            &main_frustum,
            &mut self.inst_scratch,
        );
        let (main_cut, cut_culled) = batch(
            &cut_draws,
            inst_cols,
            &self.meshes,
            &main_frustum,
            &mut self.inst_scratch,
        );
        self.trinst_scratch.clear();
        let (main_tr, tr_culled) = batch(
            &treads,
            |t: &TreadInstanceRaw| &t.base.model,
            &self.meshes,
            &main_frustum,
            &mut self.trinst_scratch,
        );
        let (main_t, tculled) = batch(
            &terrain,
            terrain_cols,
            &self.meshes,
            &main_frustum,
            &mut self.tinst_scratch,
        );
        // Water (FATE-137): the main view only; it casts no shadow.
        let mut water: Vec<Draw<TerrainInstanceRaw>> =
            f.water.iter().map(|(m, r)| (*m, 0, false, 0, *r)).collect();
        water.sort_by_key(|d| d.0);
        self.winst_scratch.clear();
        let (main_w, _) = batch(
            &water,
            terrain_cols,
            &self.meshes,
            &main_frustum,
            &mut self.winst_scratch,
        );
        // Shadow casters per cascade (FATE-128 noon perf): a draw marked
        // as casting none (`params.z` of `NO_SHADOW_CELL`, such as an
        // impostor card; pressable foliage still casts)
        // casts nowhere, and one smaller than `shadow_small_m` only into
        // the first cascade. The far cascade draws only when `far_draw`
        // says, into its layer, with its own light, maybe a part of its
        // casters. Each caster draws the coarsest level that strays from
        // its full mesh by no more than `shadow_lod_texels` of the
        // cascade's texels (FATE-128 Brawl shadows).
        let small = table.shadow_small_m;
        let lod_texels = table.shadow_lod_texels;
        let mut shadow_b = Vec::with_capacity(n_casc as usize);
        let mut cascade_vps = Vec::with_capacity(n_casc as usize);
        for (ci, c) in casc.iter().take(n_casc as usize).enumerate() {
            let far = ci + 1 == n_casc as usize && n_casc >= 2;
            let (c, part) = match (far, far_draw) {
                (false, _) => (*c, cascades::FarPart::All),
                (true, Some(d)) => (d.cascade, d.part),
                (true, None) => continue,
            };
            let (layer, light, clear) = match far_draw.filter(|_| far) {
                Some(d) => (d.layer as usize, FAR_LIGHT, d.part.clears()),
                None => (ci, ci, true),
            };
            let fr = Frustum::from_view_proj(c.view_proj);
            let casters: Vec<_> = shadow_draws
                .iter()
                .filter(|d| {
                    if d.4.params[2] == crate::NO_SHADOW_CELL {
                        return false;
                    }
                    if ci == 0 {
                        return true;
                    }
                    let Some(Some(gm)) = self.meshes.get(d.0.0 as usize) else {
                        return false;
                    };
                    gm.radius * inst_model(&d.4).x_axis.truncate().length() >= small
                })
                .enumerate()
                .filter(|(i, _)| part.has(*i))
                .map(|(_, d)| {
                    let mut d = *d;
                    if lod_texels > 0.0
                        && let Some(Some(gm)) = self.meshes.get(d.0.0 as usize)
                    {
                        let scale = inst_model(&d.4).x_axis.truncate().length();
                        d.3 = lod::shadow_level(d.3, &gm.lods, scale, c.texel, lod_texels);
                    }
                    d
                })
                .collect();
            let ground: Vec<_> = terrain
                .iter()
                .enumerate()
                .filter(|(i, _)| part.has(*i))
                .map(|(_, d)| *d)
                .collect();
            let (b, _) = batch(
                &casters,
                inst_cols,
                &self.meshes,
                &fr,
                &mut self.inst_scratch,
            );
            let (t, _) = batch(
                &ground,
                terrain_cols,
                &self.meshes,
                &fr,
                &mut self.tinst_scratch,
            );
            cascade_vps.push(c.view_proj);
            shadow_b.push((b, t, layer, light, clear, shadow_scale[ci]));
        }
        let inst_bytes: &[u8] = bytemuck::cast_slice(&self.inst_scratch);
        self.instances
            .reserve(&self.device, inst_bytes.len() as u64);
        push_stage(
            &mut self.staging_cpu,
            &mut stage_copies,
            StageDst::Instances,
            inst_bytes,
        );
        let trinst_bytes: &[u8] = bytemuck::cast_slice(&self.trinst_scratch);
        self.tread_instances
            .reserve(&self.device, trinst_bytes.len() as u64);
        push_stage(
            &mut self.staging_cpu,
            &mut stage_copies,
            StageDst::TreadInstances,
            trinst_bytes,
        );
        let tinst_bytes: &[u8] = bytemuck::cast_slice(&self.tinst_scratch);
        self.terrain_instances
            .reserve(&self.device, tinst_bytes.len() as u64);
        push_stage(
            &mut self.staging_cpu,
            &mut stage_copies,
            StageDst::TerrainInstances,
            tinst_bytes,
        );
        let winst_bytes: &[u8] = bytemuck::cast_slice(&self.winst_scratch);
        self.water_instances
            .reserve(&self.device, winst_bytes.len() as u64);
        push_stage(
            &mut self.staging_cpu,
            &mut stage_copies,
            StageDst::WaterInstances,
            winst_bytes,
        );
        // Ground decals (FATE-161): the client gathers them by distance, so
        // they go to the GPU without frustum culling, all in one draw.
        let n_ground_decals = f.ground_decals.len() as u32;
        let decal_bytes: &[u8] = bytemuck::cast_slice(&f.ground_decals);
        self.ground_decal_instances
            .reserve(&self.device, decal_bytes.len() as u64);
        push_stage(
            &mut self.staging_cpu,
            &mut stage_copies,
            StageDst::GroundDecalInstances,
            decal_bytes,
        );
        let rects_bytes: &[u8] = bytemuck::cast_slice(&f.rects);
        self.rects.reserve(&self.device, rects_bytes.len() as u64);
        push_stage(
            &mut self.staging_cpu,
            &mut stage_copies,
            StageDst::Rects,
            rects_bytes,
        );

        // Particles.
        let mut particle_counts = [0u32; 2];
        for i in 0..2 {
            match self.feed {
                FeedMode::Gpu => {
                    let need = (self.pools[i].capacity()
                        * std::mem::size_of::<crate::particles::ParticleRaw>())
                        as u64;
                    let stream: &mut Stream = &mut self.particle_bufs[i];
                    if stream.reserve(&self.device, need) {
                        self.pools[i].mark_all_dirty();
                    }
                    for (slot, run) in self.pools[i].take_dirty() {
                        let off =
                            (slot * std::mem::size_of::<crate::particles::ParticleRaw>()) as u64;
                        self.queue.write_buffer(
                            &self.particle_bufs[i].buf,
                            off,
                            bytemuck::cast_slice(run),
                        );
                    }
                    particle_counts[i] = self.pools[i].draw_count() as u32;
                }
                FeedMode::Cpu => {
                    let live = self.pools[i].evaluate(self.time);
                    self.particle_bufs[i].write(
                        &self.device,
                        &self.queue,
                        bytemuck::cast_slice(&live),
                    );
                    particle_counts[i] = live.len() as u32;
                }
            }
        }

        // Globals, decals and light matrices.
        let decals = self.decal_set.raw();
        let n_decals = decals.len().min(eff.decals as usize);
        if n_decals > 0 {
            push_stage(
                &mut self.staging_cpu,
                &mut stage_copies,
                StageDst::Decals,
                bytemuck::cast_slice(&decals[..n_decals]),
            );
        }
        let wind = self.wind.raw(self.time);
        let press = self.press.raw(cam.eye, self.time);
        let clouds = self.sky.shadow_grid(cam.eye, sun);
        let mut cascade_vp = [[[0f32; 4]; 4]; 4];
        let mut splits = [0f32; 4];
        for (i, c) in casc.iter().take(4).enumerate() {
            cascade_vp[i] = c.view_proj.to_cols_array_2d();
            splits[i] = c.far;
            // The light uniform: this cascade's view-projection, then the wind
            // (112 bytes, one staged copy).
            let mut light = [0u8; 112];
            light[..64].copy_from_slice(bytemuck::bytes_of(&cascade_vp[i]));
            light[64..].copy_from_slice(bytemuck::bytes_of(&wind));
            push_stage(
                &mut self.staging_cpu,
                &mut stage_copies,
                StageDst::Light(i),
                &light,
            );
        }
        if let Some(d) = far_draw {
            let vp = d.cascade.view_proj.to_cols_array_2d();
            let mut light = [0u8; 112];
            light[..64].copy_from_slice(bytemuck::bytes_of(&vp));
            light[64..].copy_from_slice(bytemuck::bytes_of(&wind));
            self.queue
                .write_buffer(&self.light_bufs[FAR_LIGHT], 0, &light);
        }
        let (irradiance_min, irradiance_params) =
            f.irradiance
                .as_ref()
                .map_or(([0.0; 4], [0.0; 4]), |volume| {
                    self.probe_texture.write(&self.queue, volume);
                    (
                        volume.min.extend(1.0 / volume.spacing).to_array(),
                        crate::irradiance::Volume::settings(),
                    )
                });
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            inv_view_proj: view_proj.inverse().to_cols_array_2d(),
            cascade_vp,
            eye: cam.eye.extend(self.time).to_array(),
            cam_fwd: fwd.extend(cam.near).to_array(),
            cam_right: right.extend(0.0).to_array(),
            cam_up: up.extend(0.0).to_array(),
            sun_dir: sun.extend(0.0).to_array(),
            moon_dir: l.moon_dir.extend(0.0).to_array(),
            moon_color: l.moon_color.extend(0.0).to_array(),
            headlight: f.headlight,
            irradiance_min,
            irradiance_params,
            sun_color: l.sun_color.extend(l.exposure).to_array(),
            zenith: l.sky.extend(0.0).to_array(),
            horizon: l.horizon.extend(l.fog_density).to_array(),
            ground: l.ground.extend(0.0).to_array(),
            height_fog: [
                l.height_fog.0,
                l.height_fog.1,
                l.height_fog.2.max(0.01),
                0.0,
            ],
            splits,
            shadow: [
                n_casc as f32,
                1.0 / self.shadow.size as f32,
                eff.shadow_distance,
                0.0,
            ],
            viewport: [
                w as f32,
                h as f32,
                n_decals as f32,
                f32::from(u8::from(self.manual_srgb)),
            ],
            cut: f.cuts,
            wind,
            press: press.circles,
            press_box: press.bounds,
            press_params: press.params,
            sky: self.sky.raw(cam.eye.y),
            cloud_grid: clouds.cells,
            cloud_grid_at: clouds.at,
            weather: self.weather.shader_params(),
            shadow_scale,
            shadow_layers,
        };
        push_stage(
            &mut self.staging_cpu,
            &mut stage_copies,
            StageDst::Globals,
            bytemuck::bytes_of(&globals),
        );
        self.frame_staging
            .write(&self.device, &self.queue, &self.staging_cpu);

        let vfx_bind = self.vfx_prepare(&f.vfx);
        let mut vfx_calls = 0u32;
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        for (dst, src_off, len) in stage_copies {
            let target_buf = match dst {
                StageDst::Dent => &self.dent_buf,
                StageDst::Instances => &self.instances.buf,
                StageDst::TreadInstances => &self.tread_instances.buf,
                StageDst::TerrainInstances => &self.terrain_instances.buf,
                StageDst::WaterInstances => &self.water_instances.buf,
                StageDst::GroundDecalInstances => &self.ground_decal_instances.buf,
                StageDst::Rects => &self.rects.buf,
                StageDst::Decals => &self.decals_buf,
                StageDst::Light(i) => &self.light_bufs[i],
                StageDst::Globals => &self.globals,
            };
            enc.copy_buffer_to_buffer(&self.frame_staging.buf, src_off, target_buf, 0, len);
        }
        let mut draw_calls = 0u32;
        let mut water_draws = 0u32;
        let mut shadow_calls = 0u32;
        let mut triangles = 0u64;
        let mut shadow_triangles = 0u64;

        // GPU-driven culling compute pass (main camera + shadow cascades).
        let gpu_plan = if let Some(culler) = self.culler.as_mut().filter(|c| c.enabled) {
            Some(culler.prepare_and_dispatch(
                &self.device,
                &self.queue,
                &mut enc,
                &mut self.timer,
                &self.meshes,
                &self.materials,
                &self.retained_groups,
                &f.instance_groups,
                &gpu_dynamic,
                view_proj,
                &cascade_vps,
                cam.eye,
                eff.lod_scale,
                clear_m,
                eff.far,
                self.model_lods,
                self.far_structures,
            ))
        } else {
            None
        };

        // Shadow cascades.
        for (pi, (b, t, layer, light, clear, scale)) in shadow_b.iter().enumerate() {
            let ts = self.timer.as_mut().and_then(|x| x.pass("shadows"));
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow cascade"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow.layer_views[*layer],
                    depth_ops: Some(wgpu::Operations {
                        load: if *clear {
                            wgpu::LoadOp::Clear(1.0)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: ts,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.light_binds[*light], &[]);
            if *scale < 1.0 {
                let side = self.shadow.size as f32 * scale;
                pass.set_viewport(0.0, 0.0, side, side, 0.0, 1.0);
            }
            if !t.is_empty() {
                pass.set_pipeline(&self.pipes.shadow_terrain);
                pass.set_vertex_buffer(1, self.terrain_instances.buf.slice(..));
                for bt in t {
                    if let Some(Some(gm)) = self.meshes.get(bt.mesh.0 as usize) {
                        pass.set_vertex_buffer(0, gm.vertices.slice(..));
                        pass.set_index_buffer(gm.indices.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(gm.range(bt.lod), 0, bt.first..bt.first + bt.count);
                        shadow_calls += 1;
                        shadow_triangles +=
                            (gm.range(bt.lod).len() as u64 / 3) * u64::from(bt.count);
                    }
                }
            }
            if !b.is_empty() {
                pass.set_pipeline(&self.pipes.shadow_lit);
                pass.set_vertex_buffer(1, self.instances.buf.slice(..));
                for bt in b {
                    if let Some(Some(gm)) = self.meshes.get(bt.mesh.0 as usize) {
                        pass.set_vertex_buffer(0, gm.vertices.slice(..));
                        pass.set_index_buffer(gm.indices.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(gm.range(bt.lod), 0, bt.first..bt.first + bt.count);
                        shadow_calls += 1;
                        shadow_triangles +=
                            (gm.range(bt.lod).len() as u64 / 3) * u64::from(bt.count);
                    }
                }
            }
            if let (Some(plan), Some(culler)) = (&gpu_plan, &self.culler)
                && plan.total_slots > 0
                && *clear
                && pi < plan.active_cascades
            {
                pass.set_pipeline(&self.pipes.shadow_lit);
                pass.set_vertex_buffer(0, culler.mega.vertices.slice(..));
                pass.set_vertex_buffer(1, culler.pass_compacted(1 + pi).slice(..));
                pass.set_index_buffer(culler.mega.indices.slice(..), wgpu::IndexFormat::Uint32);
                let args = culler.pass_draw_args(1 + pi);
                if culler.multi_draw_indirect {
                    pass.multi_draw_indexed_indirect(args, 0, plan.total_slots);
                    shadow_calls += 1;
                } else {
                    let stride = std::mem::size_of::<super::cull::DrawIndexedIndirectRaw>() as u64;
                    for slot in 0..plan.total_slots {
                        pass.draw_indexed_indirect(args, u64::from(slot) * stride);
                    }
                    shadow_calls += plan.total_slots;
                }
            }
        }

        // Scene.
        {
            let (view, resolve) = match &self.targets.hdr_ms {
                Some(m) => (m, Some(&self.targets.hdr)),
                None => (&self.targets.hdr, None),
            };
            let ts = self.timer.as_mut().and_then(|x| x.pass("scene"));
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: resolve,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: if resolve.is_some() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.targets.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: if self
                            .culler
                            .as_ref()
                            .is_some_and(|c| c.enabled && c.hiz_enabled)
                        {
                            wgpu::StoreOp::Store
                        } else {
                            wgpu::StoreOp::Discard
                        },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: ts,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.scene_bind, &[]);
            if let (false, Some(tb)) = (main_t.is_empty(), &self.terrain_bind) {
                pass.set_pipeline(&self.pipes.terrain);
                pass.set_bind_group(1, tb, &[]);
                pass.set_vertex_buffer(1, self.terrain_instances.buf.slice(..));
                for bt in &main_t {
                    if let Some(Some(gm)) = self.meshes.get(bt.mesh.0 as usize) {
                        pass.set_vertex_buffer(0, gm.vertices.slice(..));
                        pass.set_index_buffer(gm.indices.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(gm.range(bt.lod), 0, bt.first..bt.first + bt.count);
                        draw_calls += 1;
                        triangles += (gm.range(bt.lod).len() as u64 / 3) * u64::from(bt.count);
                    }
                }
            }
            // GPU-culled opaque lit meshes (MDI on desktop, indirect per batch on WebGPU).
            if let (Some(plan), Some(culler)) = (&gpu_plan, &self.culler)
                && !plan.main_runs.is_empty()
            {
                pass.set_vertex_buffer(0, culler.mega.vertices.slice(..));
                pass.set_vertex_buffer(1, culler.pass_compacted(0).slice(..));
                pass.set_index_buffer(culler.mega.indices.slice(..), wgpu::IndexFormat::Uint32);
                let args = culler.pass_draw_args(0);
                let stride = std::mem::size_of::<super::cull::DrawIndexedIndirectRaw>() as u64;
                let mut current: Option<(bool, u32)> = None;
                for run in &plan.main_runs {
                    if current.map(|c| c.0) != Some(run.double_sided) {
                        pass.set_pipeline(if run.double_sided {
                            &self.pipes.lit_double
                        } else {
                            &self.pipes.lit
                        });
                        pass.set_bind_group(2, &self.dent_bind, &[]);
                        current = None;
                    }
                    if current.map(|c| c.1) != Some(run.tex) {
                        let tb = self
                            .textures
                            .get(run.tex as usize)
                            .unwrap_or(&self.textures[0]);
                        pass.set_bind_group(1, tb, &[]);
                    }
                    current = Some((run.double_sided, run.tex));
                    let byte_off = u64::from(run.first_slot) * stride;
                    if culler.multi_draw_indirect {
                        pass.multi_draw_indexed_indirect(args, byte_off, run.slot_count);
                        draw_calls += 1;
                    } else {
                        for k in 0..run.slot_count {
                            pass.draw_indexed_indirect(args, byte_off + u64::from(k) * stride);
                        }
                        draw_calls += run.slot_count;
                    }
                }
            }
            pass.set_vertex_buffer(1, self.instances.buf.slice(..));
            let mut current: Option<(bool, u32)> = None;
            for bt in &main_b {
                let Some(Some(gm)) = self.meshes.get(bt.mesh.0 as usize) else {
                    continue;
                };
                if current.map(|c| c.0) != Some(bt.double) {
                    pass.set_pipeline(if bt.double {
                        &self.pipes.lit_double
                    } else {
                        &self.pipes.lit
                    });
                    pass.set_bind_group(2, &self.dent_bind, &[]);
                    current = None;
                }
                if current.map(|c| c.1) != Some(bt.tex) {
                    let tb = self
                        .textures
                        .get(bt.tex as usize)
                        .unwrap_or(&self.textures[0]);
                    pass.set_bind_group(1, tb, &[]);
                }
                current = Some((bt.double, bt.tex));
                pass.set_vertex_buffer(0, gm.vertices.slice(..));
                pass.set_index_buffer(gm.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(gm.range(bt.lod), 0, bt.first..bt.first + bt.count);
                draw_calls += 1;
                triangles += (gm.range(bt.lod).len() as u64 / 3) * u64::from(bt.count);
            }
            // See-through draws (FATE-158) after every opaque one, in the
            // dithering pipeline.
            let mut current: Option<(bool, u32)> = None;
            for bt in &main_cut {
                let Some(Some(gm)) = self.meshes.get(bt.mesh.0 as usize) else {
                    continue;
                };
                if current.map(|c| c.0) != Some(bt.double) {
                    pass.set_pipeline(if bt.double {
                        &self.pipes.lit_cut_double
                    } else {
                        &self.pipes.lit_cut
                    });
                    pass.set_bind_group(2, &self.dent_bind, &[]);
                    current = None;
                }
                if current.map(|c| c.1) != Some(bt.tex) {
                    let tb = self
                        .textures
                        .get(bt.tex as usize)
                        .unwrap_or(&self.textures[0]);
                    pass.set_bind_group(1, tb, &[]);
                }
                current = Some((bt.double, bt.tex));
                pass.set_vertex_buffer(0, gm.vertices.slice(..));
                pass.set_index_buffer(gm.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(gm.range(bt.lod), 0, bt.first..bt.first + bt.count);
                draw_calls += 1;
                triangles += (gm.range(bt.lod).len() as u64 / 3) * u64::from(bt.count);
            }
            // Treads (FATE-135), with their own pipeline and instances.
            if !main_tr.is_empty() {
                pass.set_pipeline(&self.pipes.lit_tread);
                pass.set_bind_group(2, &self.dent_bind, &[]);
                pass.set_vertex_buffer(1, self.tread_instances.buf.slice(..));
                for bt in &main_tr {
                    let Some(Some(gm)) = self.meshes.get(bt.mesh.0 as usize) else {
                        continue;
                    };
                    let tb = self
                        .textures
                        .get(bt.tex as usize)
                        .unwrap_or(&self.textures[0]);
                    pass.set_bind_group(1, tb, &[]);
                    pass.set_vertex_buffer(0, gm.vertices.slice(..));
                    pass.set_index_buffer(gm.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(gm.range(bt.lod), 0, bt.first..bt.first + bt.count);
                    draw_calls += 1;
                    triangles += (gm.range(bt.lod).len() as u64 / 3) * u64::from(bt.count);
                }
            }
            // Ground decals over the opaque scene, under the sky: the sky
            // draws only where nothing did, and decals lie on the ground.
            if n_ground_decals > 0 {
                pass.set_pipeline(&self.pipes.ground_decals);
                pass.set_vertex_buffer(0, self.ground_decal_instances.buf.slice(..));
                pass.draw(0..6, 0..n_ground_decals);
                draw_calls += 1;
                triangles += 2 * u64::from(n_ground_decals);
            }
            pass.set_pipeline(&self.pipes.sky);
            pass.draw(0..3, 0..1);
            draw_calls += 1;
            // Water over everything opaque and the sky, under particles.
            // Two passes: what gets through (multiplied), then what the water
            // sends back (added). `water_draws` counts the chunks, once.
            if !main_w.is_empty() {
                pass.set_bind_group(1, &self.water_bind, &[]);
                pass.set_vertex_buffer(1, self.water_instances.buf.slice(..));
                for (tint, pipe) in [(true, &self.pipes.water_tint), (false, &self.pipes.water)] {
                    pass.set_pipeline(pipe);
                    for bt in &main_w {
                        if let Some(Some(gm)) = self.meshes.get(bt.mesh.0 as usize) {
                            pass.set_vertex_buffer(0, gm.vertices.slice(..));
                            pass.set_index_buffer(gm.indices.slice(..), wgpu::IndexFormat::Uint32);
                            pass.draw_indexed(gm.range(bt.lod), 0, bt.first..bt.first + bt.count);
                            draw_calls += 1;
                            if tint {
                                water_draws += 1;
                                triangles +=
                                    (gm.range(bt.lod).len() as u64 / 3) * u64::from(bt.count);
                            }
                        }
                    }
                }
            }
            // Alpha (dust, smoke) first, then additive light on top.
            for (i, pipe) in [
                (1, &self.pipes.particles_alpha),
                (0, &self.pipes.particles_add),
            ] {
                if particle_counts[i] > 0 {
                    pass.set_pipeline(pipe);
                    pass.set_vertex_buffer(0, self.particle_bufs[i].buf.slice(..));
                    pass.draw(0..6, 0..particle_counts[i]);
                    draw_calls += 1;
                }
            }
            if let Some(b) = &vfx_bind {
                vfx_calls = self.vfx_draw(&mut pass, &f.vfx, b);
                draw_calls += vfx_calls;
            }
        }

        // Build previous-frame Hi-Z depth pyramid for next frame's occlusion culling.
        if let Some(culler) = self.culler.as_mut().filter(|c| c.enabled && c.hiz_enabled) {
            culler.build_hiz(
                &self.device,
                &self.queue,
                &mut enc,
                &mut self.timer,
                &self.targets.depth,
                w,
                h,
                self.eff.samples,
            );
        }

        // Impact frame (FATE-105): reads the scene, writes the second HDR
        // image, which DoF, bloom and tone mapping then read.
        let (hdr_a, hdr_b) = (self.targets.hdr.clone(), self.targets.hdr2.clone());
        let (mut scene_view, mut alt_hdr) = if self.impact_pass(&mut enc, f, &hdr_a, &hdr_b) {
            draw_calls += 1;
            (hdr_b, hdr_a)
        } else {
            (hdr_a, hdr_b)
        };

        // Volumetric lighting (quarter-res ray-marched sun shafts + night
        // headlight cones with temporal history, or screen-space god rays on Low).
        let tex_size = |w: u32, h: u32| [1.0 / w as f32, 1.0 / h as f32];
        let post_cfg = self.post;
        let mut slot = 0usize;
        let vol_cfg = post_cfg.volumetric;
        let vol_active = post_cfg.enabled
            && vol_cfg.enabled
            && (vol_cfg.intensity > 1e-4 || vol_cfg.headlight_intensity > 1e-4)
            && self.pipes.formats.hdr == wgpu::TextureFormat::Rgba16Float;
        if vol_active {
            let qw = (w / 6).max(1);
            let qh = (h / 6).max(1);
            let qt = tex_size(qw, qh);
            let prev_idx = self.volumetric_idx;
            let next_idx = 1 - prev_idx;
            let prev_vol = self.targets.volumetric[prev_idx].clone();
            let next_vol = self.targets.volumetric[next_idx].clone();

            // Project sun direction to screen UV for the screen-space god-rays fallback.
            let sun_clip = view_proj * (cam.eye + sun * 500.0).extend(1.0);
            let sun_in_front = sun_clip.w > 0.0 && sun.y > 0.01;
            let sun_uv = if sun_in_front {
                let ndc = sun_clip.truncate() / sun_clip.w;
                [ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5]
            } else {
                [0.5, 0.5]
            };

            let vol_bind = self.fullscreen_bind(
                slot,
                &scene_view,
                &prev_vol,
                [
                    [
                        vol_cfg.intensity,
                        vol_cfg.anisotropy,
                        vol_cfg.steps as f32,
                        vol_cfg.max_distance_m,
                    ],
                    [
                        vol_cfg.headlight_intensity,
                        vol_cfg.temporal_blend,
                        f32::from(u8::from(self.volumetric_ready)),
                        self.time,
                    ],
                    [qt[0], qt[1], sun_uv[0], sun_uv[1]],
                    [f32::from(u8::from(sun_in_front)), 0.0, 0.0, 0.0],
                ],
            );
            slot += 1;
            let pipe = if vol_cfg.screen_space_fallback {
                self.pipes.volumetric_godrays.clone()
            } else {
                self.pipes.volumetric_march.clone()
            };
            {
                let ts = self.timer.as_mut().and_then(|t| t.pass("volumetric"));
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("volumetric"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &next_vol,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: ts,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&pipe);
                pass.set_bind_group(0, &self.scene_bind, &[]);
                pass.set_bind_group(1, &vol_bind, &[]);
                pass.draw(0..3, 0..1);
                draw_calls += 1;
            }

            self.volumetric_idx = next_idx;
            self.volumetric_ready = true;
        }
        let vol_view = self.targets.volumetric[self.volumetric_idx].clone();

        // Gather-based half-resolution bokeh Depth of Field.
        // Skipped completely in Gameplay (0.00 ms) when DoF is off or max CoC
        // is sub-threshold, and on non-float HDR fallbacks.
        let optics_preset = self.optics.current();
        let max_coc_px = optics_preset.max_coc_px(w);
        let dof_active = post_cfg.enabled
            && post_cfg.quality != crate::post::PostQuality::Low
            && optics_preset.dof_enabled
            && max_coc_px >= 2.5
            && self.pipes.formats.hdr == wgpu::TextureFormat::Rgba16Float;
        if dof_active {
            let full_t = tex_size(w, h);
            let hw = (w / 2).max(1);
            let hh = (h / 2).max(1);
            let half_t = tex_size(hw, hh);
            let dof_a = self.targets.dof[0].clone();
            let dof_b = self.targets.dof[1].clone();

            // 1. Half-res downsample + signed thin-lens CoC_px.
            let bind_down = self.fullscreen_bind(
                slot,
                &scene_view,
                &scene_view,
                [
                    [
                        optics_preset.focal_length_mm,
                        optics_preset.f_number,
                        self.optics.focus_distance_m(),
                        optics_preset.sensor.width_mm,
                    ],
                    [w as f32, optics_preset.near_field_mult, max_coc_px, 0.0],
                    [full_t[0], full_t[1], 0.0, 0.0],
                    [0.0; 4],
                ],
            );
            slot += 1;
            let pipe_down = self.pipes.dof_coc_down.clone();
            self.fullscreen(
                &mut enc,
                "dof",
                &pipe_down,
                &bind_down,
                &dof_a,
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                &mut draw_calls,
            );

            // 2. Half-res Vogel-disc scatter-as-gather bokeh (near + far fields).
            let taps = match post_cfg.quality {
                crate::post::PostQuality::High => 24.0,
                _ => 16.0,
            };
            let bind_bokeh = self.fullscreen_bind(
                slot,
                &dof_a,
                &dof_a,
                [
                    [half_t[0], half_t[1], max_coc_px, taps],
                    [0.0; 4],
                    [0.0; 4],
                    [0.0; 4],
                ],
            );
            slot += 1;
            let pipe_bokeh = self.pipes.dof_bokeh.clone();
            self.fullscreen(
                &mut enc,
                "dof",
                &pipe_bokeh,
                &bind_bokeh,
                &dof_b,
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                &mut draw_calls,
            );

            // 3. Full-res composite into alt_hdr.
            let bind_comp = self.fullscreen_bind(
                slot,
                &scene_view,
                &dof_b,
                [[max_coc_px, 0.0, 0.0, 0.0], [0.0; 4], [0.0; 4], [0.0; 4]],
            );
            slot += 1;
            let pipe_comp = self.pipes.dof_composite.clone();
            self.fullscreen(
                &mut enc,
                "dof",
                &pipe_comp,
                &bind_comp,
                &alt_hdr,
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                &mut draw_calls,
            );
            std::mem::swap(&mut scene_view, &mut alt_hdr);
        }

        // Physically-based bloom chain.
        let bloom_levels = if post_cfg.enabled {
            post_cfg.bloom.active_mips(self.targets.bloom.len())
        } else {
            0
        };
        if bloom_levels > 0 {
            let t = tex_size(self.targets.width, self.targets.height);
            let p = [
                [post_cfg.bloom.threshold, post_cfg.bloom.knee, t[0], t[1]],
                [
                    post_cfg.bloom.radius,
                    post_cfg.bloom.firefly_clamp,
                    0.0,
                    0.0,
                ],
                [0.0; 4],
                [0.0; 4],
            ];
            let b0 = self.targets.bloom[0].0.clone();
            let bind = self.fullscreen_bind(slot, &scene_view, &scene_view, p);
            slot += 1;
            let pipe = self.pipes.bloom_prefilter.clone();
            self.fullscreen(
                &mut enc,
                "bloom",
                &pipe,
                &bind,
                &b0,
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                &mut draw_calls,
            );
            for i in 1..bloom_levels {
                let (src, sw, sh) = self.targets.bloom[i - 1].clone();
                let dst = self.targets.bloom[i].0.clone();
                let t = tex_size(sw, sh);
                let bind = self.fullscreen_bind(
                    slot,
                    &src,
                    &src,
                    [[0.0, 0.0, t[0], t[1]], [0.0; 4], [0.0; 4], [0.0; 4]],
                );
                slot += 1;
                let pipe = self.pipes.bloom_down.clone();
                self.fullscreen(
                    &mut enc,
                    "bloom",
                    &pipe,
                    &bind,
                    &dst,
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    &mut draw_calls,
                );
            }
            for i in (1..bloom_levels).rev() {
                let (src, sw, sh) = self.targets.bloom[i].clone();
                let dst = self.targets.bloom[i - 1].0.clone();
                let t = tex_size(sw, sh);
                let bind = self.fullscreen_bind(
                    slot,
                    &src,
                    &src,
                    [
                        [0.0, 0.0, t[0], t[1]],
                        [post_cfg.bloom.radius, 0.0, 0.0, 0.0],
                        [0.0; 4],
                        [0.0; 4],
                    ],
                );
                slot += 1;
                let pipe = self.pipes.bloom_up.clone();
                self.fullscreen(
                    &mut enc,
                    "bloom",
                    &pipe,
                    &bind,
                    &dst,
                    wgpu::LoadOp::Load,
                    &mut draw_calls,
                );
            }
        }

        // 1x1 GPU temporal auto-exposure from the smallest bloom mip.
        let auto_exp_on = post_cfg.enabled && post_cfg.exposure.enabled && bloom_levels > 0;
        let exp_view = if auto_exp_on {
            let prev_idx = self.exposure_idx;
            let next_idx = 1 - prev_idx;
            let smallest_mip = self.targets.bloom[bloom_levels - 1].0.clone();
            let prev_exp = self.targets.exposure[prev_idx].clone();
            let next_exp = self.targets.exposure[next_idx].clone();
            let e = post_cfg.exposure;
            let bind = self.fullscreen_bind(
                slot,
                &smallest_mip,
                &prev_exp,
                [
                    [e.key_value, e.min_exposure, e.max_exposure, self.last_dt],
                    [
                        e.speed_up,
                        e.speed_down,
                        f32::from(u8::from(self.exposure_ready)),
                        0.0,
                    ],
                    [0.0; 4],
                    [0.0; 4],
                ],
            );
            slot += 1;
            let pipe = self.pipes.exposure.clone();
            self.fullscreen(
                &mut enc,
                "exposure",
                &pipe,
                &bind,
                &next_exp,
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                &mut draw_calls,
            );
            self.exposure_idx = next_idx;
            self.exposure_ready = true;
            next_exp
        } else {
            self.targets.exposure[self.exposure_idx].clone()
        };

        // Tone map + fused lens pass (auto-exposure, radial CA, energy-conserving
        // bloom mix, ACES, vignette, sRGB, film grain) into LDR A.
        let hdr = scene_view.clone();
        let b0 = self.targets.bloom[0].0.clone();
        let ldr = self.targets.ldr.clone();
        let inv_mips = if bloom_levels > 0 {
            1.0 / bloom_levels as f32
        } else {
            0.0
        };
        let ca_str = if post_cfg.enabled {
            post_cfg.ca.effective_intensity()
        } else {
            0.0
        };
        let vig_str = if post_cfg.enabled && post_cfg.vignette.enabled {
            post_cfg.vignette.intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let grain_str = if post_cfg.enabled && post_cfg.grain.enabled {
            post_cfg.grain.intensity.clamp(0.0, 0.2)
        } else {
            0.0
        };
        let flags = u32::from(auto_exp_on) | (u32::from(vol_active) << 1);
        let bind = self.fullscreen_bind4(
            slot,
            &hdr,
            &b0,
            &exp_view,
            &vol_view,
            [
                [
                    l.exposure,
                    post_cfg.bloom.scatter,
                    inv_mips,
                    post_cfg.bloom.dirt_intensity,
                ],
                [l.grade.x, l.grade.y, l.grade.z, flags as f32],
                [ca_str, vig_str, post_cfg.vignette.smoothness, aspect],
                [
                    grain_str,
                    post_cfg.grain.response,
                    self.time,
                    post_cfg.vignette.roundness,
                ],
            ],
        );
        let pipe = self.pipes.tonemap.clone();
        self.fullscreen(
            &mut enc,
            "tonemap",
            &pipe,
            &bind,
            &ldr[0],
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            &mut draw_calls,
        );

        // Post slot: ping-pong between the LDR buffers.
        let mut cur = 0usize;
        let t = tex_size(w, h);
        for (id, params) in &f.post {
            let Some(pipe) = self.post_effects.get(id.0 as usize).cloned() else {
                continue;
            };
            slot += 1;
            let bind = self.fullscreen_bind(
                slot,
                &ldr[cur],
                &hdr,
                [
                    [params[0], params[1], params[2], params[3]],
                    [params[4], params[5], params[6], params[7]],
                    [self.time, t[0], t[1], aspect],
                    [0.0; 4],
                ],
            );
            self.fullscreen(
                &mut enc,
                "post",
                &pipe,
                &bind,
                &ldr[1 - cur],
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                &mut draw_calls,
            );
            cur = 1 - cur;
        }

        // Present (FXAA) and the overlay.
        slot += 1;
        let srgb_target = !self.manual_srgb;
        let bind = self.fullscreen_bind(
            slot,
            &ldr[cur],
            &ldr[cur],
            [
                [
                    f32::from(u8::from(eff.fxaa)),
                    t[0],
                    t[1],
                    f32::from(u8::from(srgb_target)),
                ],
                [0.0; 4],
                [0.0; 4],
                [0.0; 4],
            ],
        );
        {
            let ts = self.timer.as_mut().and_then(|x| x.pass("present"));
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: ts,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipes.present);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
            draw_calls += 1;
            if !f.rects.is_empty() {
                pass.set_pipeline(&self.pipes.overlay);
                pass.set_bind_group(0, &self.scene_bind, &[]);
                pass.set_vertex_buffer(0, self.rects.buf.slice(..));
                pass.draw(0..6, 0..f.rects.len() as u32);
                draw_calls += 1;
            }
            draw_calls += self.ui_draw(&mut pass, f);
        }
        self.ui_end_frame();
        if let Some(t) = &mut self.timer {
            t.resolve(&mut enc);
        }

        let live = self.pools.iter().map(|p| p.live(self.time)).sum::<usize>();
        self.stats = crate::RenderStats {
            draw_calls: draw_calls + shadow_calls,
            shadow_draw_calls: shadow_calls,
            triangles,
            shadow_triangles,
            instances: (main_b.iter().map(|b| b.count).sum::<u32>()
                + main_cut.iter().map(|b| b.count).sum::<u32>()
                + main_tr.iter().map(|b| b.count).sum::<u32>()
                + main_t.iter().map(|b| b.count).sum::<u32>()
                + gpu_plan.as_ref().map_or(0, |p| p.total_instances)),
            culled: culled + cut_culled + tr_culled + tculled,
            merged_groups,
            particles: live as u32,
            decals: n_decals as u32,
            vfx_draws: vfx_calls,
            water_draws,
            ground_decals: n_ground_decals,
            gpu_ms: std::mem::take(&mut self.stats.gpu_ms),
            gpu_frame_ms: self.stats.gpu_frame_ms,
            gpu_post_ms: self.stats.gpu_post_ms,
        };
        enc.finish()
    }
}
