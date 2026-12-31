//! Drawing structures, loot caches, Hollow drones, cranes and weapon effects.

use super::*;

/// The plasma dart's length at its preset scale, m: a tracer's stretch is
/// the path covered in a tick over this (FATE-49).
pub(super) const TRACER_LIBRARY_LEN_M: f32 = 1.2;

/// On a structure entity whose glb draws replaced its boxes (FATE-98).
#[derive(Component)]
pub(super) struct StructureDrawn;

/// On a world loot cache (FATE-128) once drawn: for each moving part's
/// draw, its index in the `Visual`, the part and its rest pose.
#[derive(Component)]
pub(super) struct CacheDrawn(pub(super) Vec<(usize, fate_game::world_caches::CachePart, Mat4)>);

/// On a Hollow drone whose glb replaced its ball (FATE-50 part 2): each
/// node's rest pose and its draws, posed every frame by
/// [`fate_game::ai::anim::node_poses`].
#[derive(Component)]
pub(super) struct DroneDrawn {
    pub(super) nodes: Vec<(String, Mat4)>,
    pub(super) draws: Vec<(usize, MeshId, MaterialId)>,
}

/// Hands the renderer each ported effect's geometry as it arrives
/// (FATE-132: `assets/vfx/<id>.vfxgeo` streams like the vehicle models; on
/// native the renderer reads it from disk itself).
pub(super) fn stream_vfx_geometry() {
    for id in fate_render::vfx::geometry_missing() {
        let Some(src) = fate_render::vfx::ported(id) else {
            continue;
        };
        if let assets::Fetch::Ready(bytes) = assets::file(&src.geometry_path()) {
            fate_render::vfx::provide_geometry(id, bytes.to_vec());
        }
    }
}

impl Demo {
    /// The weapons' effects the game does not send as events (FATE-49):
    /// a plasma-bolt on every tracer round in flight (one in three), and
    /// steam from a gun while it is locked by an overheat.
    pub(super) fn weapon_fx(&mut self) {
        use fate_core::vfx::{VfxEvent, VfxKind};
        let rounds: Vec<(fate_core::Vec3, fate_core::Vec3)> = self
            .app
            .world
            .get_resource::<fate_game::weapons::Projectiles>()
            .map(|p| {
                p.0.iter()
                    .filter(|r| r.tracer)
                    .map(|r| (r.pos, r.vel))
                    .collect()
            })
            .unwrap_or_default();
        // One tracer per round. A round crosses a 25 m range in about two
        // ticks (15 m a tick), so the dart is drawn stretched over the
        // stretch of its path the round covered in the last tick, ending
        // where the round is between ticks: a streak, as a tracer reads. When
        // its round lands the instance fades out where it was (the sim's
        // sparks mark the hit).
        // The pool keeps live instances (plasma-bolt fades in over 0.35 s):
        // new ones skip the fade-in, and spare ones are parked at zero scale.
        let alpha = self
            .app
            .world
            .get_resource::<fate_core::FrameTime>()
            .map_or(1.0, |t| t.alpha);
        let dt = fate_core::DT_F64 as f32;
        for k in rounds.len()..self.tracers.len() {
            let (h, last) = self.tracers[k];
            if let (Some(_), Some(e)) = (last, self.vfx.get_mut(h)) {
                fate_render::vfx::Vfx::stop(e);
                // A fresh instance takes its place in the pool.
                self.tracers[k].0 = fate_render::vfx::VfxHandle::NONE;
            }
            self.tracers[k].1 = None;
        }
        for k in 0..self.tracers.len() {
            if (self.tracers[k].0 == fate_render::vfx::VfxHandle::NONE
                || self.vfx.get_mut(self.tracers[k].0).is_none())
                && let Some(h) = self.vfx.spawn("plasma-bolt", Mat4::ZERO, 1.0)
            {
                if let Some(e) = self.vfx.get_mut(h) {
                    fate_render::vfx::Vfx::update(e, 0.4);
                }
                self.tracers[k].0 = h;
            }
        }
        while self.tracers.len() < rounds.len() {
            let Some(h) = self.vfx.spawn("plasma-bolt", Mat4::ZERO, 1.0) else {
                break;
            };
            if let Some(e) = self.vfx.get_mut(h) {
                fate_render::vfx::Vfx::update(e, 0.4);
            }
            self.tracers.push((h, None));
        }
        for k in 0..self.tracers.len() {
            let (h, _) = self.tracers[k];
            let Some(e) = self.vfx.get_mut(h) else {
                continue;
            };
            match rounds.get(k) {
                Some((pos, vel)) => {
                    // The head between ticks, and the streak behind it.
                    let head = *pos - *vel * (dt * (1.0 - alpha));
                    let tail = head - *vel * dt;
                    e.transform = Mat4::from_rotation_translation(
                        fate_core::Quat::from_rotation_arc(
                            fate_core::Vec3::X,
                            vel.normalize_or(fate_core::Vec3::NEG_Z),
                        ),
                        (head + tail) * 0.5,
                    );
                    e.stretch = (head.distance(tail) / TRACER_LIBRARY_LEN_M).max(1.0);
                    self.tracers[k].1 = Some(*pos);
                }
                None => e.transform = Mat4::ZERO,
            }
        }
        // Overheat: steam from the weapon while its lock lasts.
        let mut locked: Vec<(Entity, fate_core::Vec3)> = Vec::new();
        if let (Some(arms), Some(vs)) = (
            self.app
                .world
                .get_resource::<fate_game::weapons::Armaments>(),
            self.app
                .world
                .get_resource::<fate_game::vehicle::Vehicles>(),
        ) {
            for (ve, arm) in &arms.0 {
                let Some(entry) = vs.0.iter().find(|v| v.entity == *ve) else {
                    continue;
                };
                for m in arm.mounts.iter().filter(|m| m.lock_left > 0.0) {
                    let Some(pe) = entry.parts.get(m.part).copied() else {
                        continue;
                    };
                    let Some(t) = self.app.world.get::<Transform>(pe) else {
                        continue;
                    };
                    locked.push((pe, t.pos + t.rot * m.pivot));
                }
            }
        }
        let tick = self.app.world.resource::<fate_core::Tick>().0;
        for (pe, pos) in &locked {
            if self.venting.insert(*pe) {
                self.vfx.handle_event(&VfxEvent {
                    kind: VfxKind::RadiatorSteam,
                    pos: *pos,
                    normal: fate_core::Vec3::Y,
                    intensity: 0.4,
                    attach: Some(*pe),
                    tick,
                });
            }
            self.vfx.follow(*pe, *pos);
        }
        let cooled: Vec<Entity> = self
            .venting
            .iter()
            .filter(|e| !locked.iter().any(|(l, _)| l == *e))
            .copied()
            .collect();
        for pe in cooled {
            self.venting.remove(&pe);
            self.vfx.handle_event(&VfxEvent {
                kind: VfxKind::Stop,
                pos: fate_core::Vec3::ZERO,
                normal: fate_core::Vec3::Y,
                intensity: 0.0,
                attach: Some(pe),
                tick,
            });
        }
    }

    /// Gives each structure entity (FATE-98) its glb node's textured
    /// draws in place of its collision boxes, once the glb is here (it
    /// streams in on the web; until then the boxes show).
    pub(super) fn draw_structures(&mut self, r: &mut Renderer) {
        use fate_game::structure::StructureModel;
        let todo: Vec<(Entity, StructureModel)> = {
            let mut q = self
                .app
                .world
                .query_filtered::<(Entity, &StructureModel), Without<StructureDrawn>>();
            q.iter(&self.app.world)
                .map(|(e, m)| (e, m.clone()))
                .collect()
        };
        for (e, m) in todo {
            if !self.structure_models.contains_key(&m.model) {
                let Some(loaded) = showcase::UploadedModel::load(r, &m.model) else {
                    continue;
                };
                self.structure_models.insert(m.model.clone(), loaded);
            }
            let model = &self.structure_models[&m.model];
            let Some(draws) = model.draws.get(&m.node) else {
                continue;
            };
            let local = iso_mat(&m.local);
            let mut parts: Vec<(MeshId, MaterialId, Mat4)> = draws
                .iter()
                .map(|(mesh, mat)| (*mesh, *mat, local))
                .collect();
            let mut track: Vec<Option<usize>> = vec![None; parts.len()];
            let mut wheel: Vec<Option<(usize, f32)>> = vec![None; parts.len()];
            // The excavator's treads (FATE-135): its tread nodes are its
            // node's children in the glb, drawn with it at their pose
            // relative to it, and marked as treads.
            let tracked = self
                .app
                .world
                .get::<fate_game::excavator::Excavator>(e)
                .is_some();
            if tracked && let Some(own) = model.model.nodes.get(&m.node) {
                let look = &fate_game::excavator::ExcavatorRules::builtin().treads;
                for (i, n) in look.nodes.iter().enumerate() {
                    let (Some(node), Some(d)) = (model.model.nodes.get(n), model.draws.get(n))
                    else {
                        continue;
                    };
                    let rel = local * own.world.inverse() * node.world;
                    for (mesh, mat) in d {
                        parts.push((*mesh, *mat, rel));
                        track.push(Some(i));
                        wheel.push(None);
                    }
                }
                // The running gear turns with its tread (FATE-135).
                for (i, names) in look.wheels.iter().enumerate() {
                    for n in names {
                        let (Some(node), Some(d)) = (model.model.nodes.get(n), model.draws.get(n))
                        else {
                            continue;
                        };
                        let rel = local * own.world.inverse() * node.world;
                        let radius = wheel_radius(node);
                        for (mesh, mat) in d {
                            parts.push((*mesh, *mat, rel));
                            track.push(None);
                            wheel.push((radius > 0.0).then_some((i, radius)));
                        }
                    }
                }
            }
            // A world loot cache's moving parts (FATE-128): child nodes,
            // drawn at their rest pose and swung open by `pose_caches`.
            let mut cache_parts = Vec::new();
            if let Some(c) = self.app.world.get::<fate_game::world_caches::Cache>(e)
                && let Some(def) = fate_game::world_caches::kind_def(c.kind)
                && let Some(own) = model.model.nodes.get(&m.node)
            {
                for part in &def.parts {
                    let (Some(node), Some(d)) = (
                        model.model.nodes.get(&part.node),
                        model.draws.get(&part.node),
                    ) else {
                        continue;
                    };
                    let rel = local * own.world.inverse() * node.world;
                    for (mesh, mat) in d {
                        cache_parts.push((parts.len(), part.clone(), rel));
                        parts.push((*mesh, *mat, rel));
                        track.push(None);
                        wheel.push(None);
                    }
                }
            }
            // A Scrapyard prop's moving parts (FATE-62): child nodes drawn
            // at their angle about their hinge (a part hung from another
            // turns with it).
            if let Some(yp) = self.app.world.get::<fate_game::yard_props::YardParts>(e)
                && let Some(own) = model.model.nodes.get(&m.node)
            {
                let base = local * own.world.inverse();
                // A part's turn in the model frame, with every part it
                // hangs from (cab, then boom, then magnet).
                let pose = |name: &str| -> Option<Mat4> {
                    let mut m = Mat4::IDENTITY;
                    let mut at = Some(name.to_string());
                    let mut hops = 0;
                    while let Some(n) = at {
                        let part = yp.0.iter().find(|p| p.node == n)?;
                        let node = model.model.nodes.get(&n)?;
                        m = node.world * Mat4::from_quat(part.turn()) * node.world.inverse() * m;
                        at = part.parent.clone();
                        hops += 1;
                        if hops > 8 {
                            break;
                        }
                    }
                    Some(m)
                };
                for part in &yp.0 {
                    let (Some(node), Some(d)) = (
                        model.model.nodes.get(&part.node),
                        model.draws.get(&part.node),
                    ) else {
                        continue;
                    };
                    let mut m4 = Mat4::from_quat(part.turn());
                    m4 = node.world * m4;
                    if let Some(parent) = part.parent.as_deref().and_then(pose) {
                        m4 = parent * m4;
                    }
                    let rel = base * m4;
                    for (mesh, mat) in d {
                        parts.push((*mesh, *mat, rel));
                        track.push(None);
                        wheel.push(None);
                    }
                }
            }
            let mut ent = self.app.world.entity_mut(e);
            ent.insert((Visual(parts), StructureDrawn));
            if !cache_parts.is_empty() {
                ent.insert(CacheDrawn(cache_parts));
            }
            if track.iter().any(Option::is_some) {
                ent.insert(Treads {
                    track,
                    wheel,
                    scroll_m: [0.0; 2],
                });
            }
        }
    }

    /// Swings each drawn cache's moving parts (FATE-128): shut until it has
    /// been scavenged, then open.
    pub(super) fn pose_caches(&mut self) {
        use fate_game::scavenge::SalvageNode;
        use fate_game::world_caches::{Cache, part_turn};
        let mut q = self
            .app
            .world
            .query::<(&SalvageNode, &CacheDrawn, &mut Visual)>();
        for (n, drawn, mut vis) in q.iter_mut(&mut self.app.world) {
            let open = Cache::open(n);
            for (i, part, rest) in &drawn.0 {
                if let Some(v) = vis.0.get_mut(*i) {
                    v.2 = *rest * Mat4::from_quat(part_turn(part, open));
                }
            }
        }
    }

    /// Draws each Hollow drone (FATE-50 part 2) with its kind's glb in
    /// place of its ball, once the glb is here (it streams in on the web),
    /// and poses its moving parts every frame: rotors spin, Wasp arms bank
    /// into the flight direction, Skitter legs walk with the ground covered.
    pub(super) fn draw_drones(&mut self, r: &mut Renderer) {
        use fate_game::ai::{Drone, HollowFile, anim};
        let Some(rules) = self.app.world.get_resource::<HollowFile>().cloned() else {
            return;
        };
        let todo: Vec<(Entity, usize)> = {
            let mut q = self
                .app
                .world
                .query_filtered::<(Entity, &Drone), Without<DroneDrawn>>();
            q.iter(&self.app.world).map(|(e, d)| (e, d.kind)).collect()
        };
        for (e, kind) in todo {
            let Some(path) = rules.kinds.get(kind).and_then(|k| k.model.clone()) else {
                continue;
            };
            if !self.structure_models.contains_key(&path) {
                let Some(loaded) = showcase::UploadedModel::load(r, &path) else {
                    continue;
                };
                self.structure_models.insert(path.clone(), loaded);
            }
            let model = &self.structure_models[&path];
            let mut nodes = Vec::new();
            let mut draws = Vec::new();
            for (name, node) in &model.model.nodes {
                if name.starts_with("COL_") || name.starts_with("ANCHOR_") {
                    continue;
                }
                let Some(d) = model.draws.get(name) else {
                    continue;
                };
                for (mesh, mat) in d {
                    draws.push((nodes.len(), *mesh, *mat));
                }
                nodes.push((name.clone(), node.world));
            }
            self.app
                .world
                .entity_mut(e)
                .insert(DroneDrawn { nodes, draws });
        }
        let time_s =
            self.app.world.resource::<fate_core::Tick>().0 as f32 / fate_core::TICK_HZ as f32;
        let mut q = self.app.world.query::<(&Drone, &DroneDrawn, &mut Visual)>();
        for (d, drawn, mut vis) in q.iter_mut(&mut self.app.world) {
            let Some(def) = rules.kinds.get(d.kind) else {
                continue;
            };
            let poses = anim::node_poses(def, d, time_s, &drawn.nodes);
            vis.0 = drawn
                .draws
                .iter()
                .map(|(i, mesh, mat)| (*mesh, *mat, poses[*i].1))
                .collect();
        }
    }

    /// Crane ropes and magnet targets (FATE-125): the rope is a thin box from
    /// the boom tip to the hook, and the item E would pick up gets a flat
    /// marker on its top.
    pub(super) fn draw_cranes(&mut self, r: &mut Renderer, f: &mut Frame) {
        let overlays = fate_game::crane::overlays(&self.app.world);
        if overlays.is_empty() {
            return;
        }
        let (cube, rope, mark) = *self.crane_art.get_or_insert_with(|| {
            let cube = MeshData::from_shape(&Shape::Cuboid(fate_core::Vec3::splat(0.5)))
                .expect("a box mesh");
            (
                r.upload_mesh(&cube),
                r.upload_material(&MaterialDesc {
                    roughness: 0.6,
                    ..MaterialDesc::solid([0.08, 0.08, 0.08])
                }),
                r.upload_material(&MaterialDesc {
                    emissive: [1.6, 1.1, 0.1],
                    ..MaterialDesc::solid([1.0, 0.75, 0.1])
                }),
            )
        });
        for o in overlays {
            let (a, b) = o.rope;
            let d = b - a;
            let len = d.length();
            if len > 1e-3 {
                let rot = fate_core::Quat::from_rotation_arc(fate_core::Vec3::Y, d / len);
                f.draw(
                    cube,
                    rope,
                    Mat4::from_scale_rotation_translation(
                        fate_core::Vec3::new(0.04, len, 0.04),
                        rot,
                        (a + b) * 0.5,
                    ),
                );
            }
            if let Some((c, h)) = o.target {
                let top = c + fate_core::Vec3::Y * (h.y + 0.02);
                f.draw(
                    cube,
                    mark,
                    Mat4::from_scale_rotation_translation(
                        fate_core::Vec3::new(h.x * 2.0 + 0.2, 0.03, h.z * 2.0 + 0.2),
                        fate_core::Quat::IDENTITY,
                        top,
                    ),
                );
            }
        }
    }
}
