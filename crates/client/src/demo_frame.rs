//! [`Demo::frame`]'s phases, in the order it runs them: simulation, saves,
//! props and effects, terrain, meshes, the camera, then the draw list.

use super::*;

/// What the camera phase hands the draw list.
pub(super) struct FrameView {
    pub(super) alpha: f32,
    pub(super) tick: Tick,
    /// The followed vehicle's root part.
    pub(super) root: Option<Entity>,
    /// The own body for the orbit rig, and the entities that draw see-through.
    pub(super) own: (fate_render::RigBody, Vec<Entity>),
    pub(super) cam: Camera,
    pub(super) origin: fate_core::WorldOrigin,
    pub(super) cuts: [fate_render::SeeThrough; 2],
}

/// `e`'s pose at interpolation `alpha`, if it has one.
pub(super) fn shown(world: &World, e: Entity, alpha: f32) -> Option<Transform> {
    let cur = world.get::<Transform>(e)?;
    let prev = world.get::<PrevTransform>(e)?;
    Some(interp(&prev.0, cur, alpha))
}

impl Demo {
    /// Steps the simulation (or the networked session, or a cutscene
    /// preview) by `dt`, then the lighting hour.
    pub(super) fn frame_sim(&mut self, r: &mut Renderer, dt: f64) {
        let p = phase("sim");
        match self.preview.as_mut() {
            Some(p) => {
                if p.playing {
                    p.t = (p.t + dt as f32).min(p.timeline.duration_s);
                }
            }
            // A networked match never pauses: the server does not wait.
            None if self.paused && self.net.is_none() => {}
            None => {
                // Far chunk loads share the frame's streaming deadline (FATE-131).
                #[cfg(target_arch = "wasm32")]
                if let Some(mut t) = self
                    .app
                    .world
                    .get_resource_mut::<fate_game::terrain::Terrain>()
                    && let Some((_, ms)) = t.residency.config.far_budget.as_mut()
                {
                    *ms =
                        stream_budget(f64::from(fate_world::residency::client_budget().web)) as f32;
                }
                let before = self.mission_complete();
                if self.net.is_some() {
                    self.net_frame(dt);
                } else {
                    self.app.run_frame(dt);
                }
                if before == Some(false) && self.mission_complete() == Some(true) {
                    self.mission_finished = true;
                }
            }
        }
        drop(p);
        // Online, the hour is the server's: every client in the match sees
        // the same sun. Until the first time sync the lighting stays put.
        let hour = if let Some(net) = &self.net {
            let now_us = ((clock_ms() - net.start_ms) * 1000.0).max(0.0) as u64;
            let tick = net.play.server_tick(now_us);
            self.weather_clock = tick.map(|t| t * fate_core::DT_F64);
            tick.map(fate_render::day_night::Clock::server_hour)
        } else {
            self.lighting_clock.as_mut().map(|clock| clock.advance(dt))
        };
        if let Some(hour) = hour {
            r.lighting = fate_render::day_night::sample(hour);
        }
    }

    /// Autosave and the store's replies.
    pub(super) fn frame_save_meta(&mut self, dt: f64) {
        let p = phase("save_meta");
        self.persist.autosave(&mut self.app, dt);
        // The store answers this frame's requests; the replies arrive at the
        // start of the next tick (FATE-136).
        self.persist.drain(&mut self.app);
        drop(p);
    }

    /// Props, drones, cutscene state and effects for this frame.
    pub(super) fn frame_props_vfx(&mut self, r: &mut Renderer, dt: f64) {
        let p = phase("props_vfx");
        // Sliced glb preparation (single-threaded web build, FATE-131).
        #[cfg(target_arch = "wasm32")]
        showcase::pump(clock_ms, stream_budget(1.0));
        #[cfg(not(target_arch = "wasm32"))]
        showcase::pump(clock_ms, showcase::GLB_SLICE_BUDGET_MS);
        self.draw_structures(r);
        self.pose_caches();
        self.draw_drones(r);
        self.follow_host();
        self.cinema = self.update_cinema(dt as f32);
        if let Some(s) = self.showcase.as_mut() {
            s.update(r);
        }
        if let Some(v) = self.vfx_view.as_mut() {
            v.update(dt as f32);
        }
        // Game VfxEvents (FATE-31 and later) become effects.
        if let Some(mut msgs) = self
            .app
            .world
            .get_resource_mut::<fate_core::bevy_ecs::message::Messages<fate_core::vfx::VfxEvent>>()
        {
            let evs: Vec<_> = msgs.drain().collect();
            for ev in &evs {
                self.vfx.handle_event(ev);
            }
        }
        self.weapon_fx();
        self.vfx.update(dt as f32);
        drop(p);
    }

    /// Terrain streaming and the foliage, grass, roadside and ambient gathers.
    pub(super) fn frame_terrain(&mut self, r: &mut Renderer, dt: f64) {
        let p = phase("terrain");
        if let Some(t) = self.terrain.as_mut() {
            t.frame(r);
        }
        if let Some(g) = self.game_terrain.as_mut() {
            let at = (self.mode == CameraMode::Orbit).then_some(self.orbit.target);
            g.frame(r, &mut self.app, at);
        }
        if self
            .app
            .world
            .contains_resource::<fate_game::foliage::Foliage>()
        {
            let eye = self.last_eye;
            // The open world's clouds (FATE-128 sky; the weather's cover
            // once it lands).
            r.set_cloud_cover(fate_render::sky::SkyParams::builtin().cover);
            {
                let _p = fate_core::prof::span("foliage gather");
                self.foliage.frame(r, &self.app, eye);
            }
            let _p = fate_core::prof::span("grass gather");
            self.grass.frame(r, &self.app, eye);
            // Grass and bushes bend under the vehicles (FATE-128 motion).
            r.press_foliage(&foliage_view::vehicle_pressers(&self.app));
            drop(_p);
            let _p = fate_core::prof::span("roadside and ambient gather");
            self.roadside.frame(r, &self.app, eye);
            self.look.frame(r, &self.app, eye, dt);
            self.ambient.dust_scale = self.look.dust;
            self.ambient.frame(r, &self.app, eye, dt);
            self.trails.frame(r, &self.app, eye, dt as f32);
            let _p = fate_core::prof::span("ground decals and weather");
            self.decals.frame(r, &self.app, eye);
            self.weather
                .frame(r, &self.app, eye, dt, self.weather_clock);
        } else {
            r.weather = fate_render::WeatherLook::default();
        }
        drop(p);
    }

    /// Meshes for bodies spawned since the scene started, the art vehicles
    /// and their fade-in.
    pub(super) fn frame_meshes(&mut self, r: &mut Renderer, dt: f64) {
        let p = phase("meshes");
        // Bodies spawned since the scene started (soil clumps) get meshes.
        if let Some(mat) = self.late_material {
            let mut q = self
                .app
                .world
                .query_filtered::<(Entity, &BodyShapes, Option<&Tint>), Without<Visual>>();
            let new: Vec<(Entity, BodyShapes, Option<Tint>)> = q
                .iter(&self.app.world)
                .map(|(e, b, t)| (e, b.clone(), t.cloned()))
                .collect();
            // Vehicles spawned in play (Mission 1's pickup) wait for their
            // glb in primer grey too (FATE-119).
            let art = art_part_set(&self.app.world);
            let primer = fate_render::GraphicsTable::builtin().loading_primer;
            for (e, b, tint) in new {
                let is_art = art.contains(&e);
                let parts = b
                    .shapes
                    .iter()
                    .enumerate()
                    .filter_map(|(k, (shape, iso))| {
                        let mesh = MeshData::from_shape(shape)?;
                        let m = if is_art {
                            tint_material(r, &mut self.tints, primer)
                        } else {
                            tint.as_ref()
                                .and_then(|t| t.0.get(k).or(t.0.last()).copied())
                                .map_or(mat, |c| tint_material(r, &mut self.tints, c))
                        };
                        Some((
                            r.upload_mesh(&mesh),
                            m,
                            Mat4::from_rotation_translation(iso.rot, iso.pos),
                        ))
                    })
                    .collect();
                self.app.world.entity_mut(e).insert(Visual(parts));
            }
        }
        self.refresh_vehicles(r);
        let fade_s = fate_render::GraphicsTable::builtin().model_fade_s.max(1e-3);
        let mut fading = self.app.world.query::<&mut VehicleGroup>();
        for mut g in fading.iter_mut(&mut self.app.world) {
            if g.fade > 0.0 {
                g.fade = (g.fade - dt as f32 / fade_s).max(0.0);
            }
        }
        drop(p);
    }

    /// The frame's camera: focus, turntable, chase, the orbit rig or a
    /// cutscene shot, then the aim HUD and the see-through cuts.
    pub(super) fn frame_camera(&mut self, r: &mut Renderer, dt: f64) -> FrameView {
        let p = phase("camera");
        let alpha = self.app.world.resource::<FrameTime>().alpha;
        let tick = *self.app.world.resource::<Tick>();

        let focus = self.focus.and_then(|e| shown(&self.app.world, e, alpha));
        // While the alien flies as a spark (FATE-46) the camera follows the
        // spark, facing the way it flies (or the wreck's way while it hovers).
        let focus = match self
            .app
            .world
            .get_resource::<fate_game::spark::SparkState>()
            .and_then(|s| s.flying.as_ref())
        {
            Some(sp) => {
                let flat = fate_core::Vec3::new(sp.vel.x, 0.0, sp.vel.z);
                let rot = if flat.length_squared() > 0.01 {
                    fate_core::Quat::from_rotation_arc(fate_core::Vec3::NEG_Z, flat.normalize())
                } else {
                    focus.map_or(fate_core::Quat::IDENTITY, |f| f.rot)
                };
                Some(Transform { pos: sp.pos, rot })
            }
            None => focus,
        };
        // The garage screen's turntable takes over the camera.
        let root = self.vehicle().map(|v| v.parts[0]);
        let turntable = match (
            self.turntable.as_mut(),
            root.and_then(|e| shown(&self.app.world, e, alpha)),
        ) {
            (Some(tt), Some(t)) => {
                tt.idle_s += dt as f32;
                if tt.idle_s > TURNTABLE_IDLE_S {
                    tt.yaw += TURNTABLE_RAD_S * dt as f32;
                }
                Some(
                    OrbitCamera {
                        target: t.pos + fate_core::Vec3::Y * 0.6,
                        yaw: tt.yaw,
                        pitch: tt.pitch,
                        distance: tt.distance,
                    }
                    .camera(),
                )
            }
            _ => None,
        };
        // A possessed machine or a big vehicle has its own chase camera,
        // and the sweep skips its own bodies (FATE-53 QA, finding 2).
        self.apply_host_camera();
        let host_bodies = self.host_bodies();
        // The followed vehicle's boxes, for the orbit rig and the
        // see-through fade (FATE-158): only the player's orbit view uses
        // them, so the other views cost what they did.
        let focus_pos = focus.map_or(fate_core::Vec3::ZERO, |t| t.pos);
        let rig_on = self.mode == CameraMode::Orbit && self.orbit_framed && turntable.is_none();
        let own = if rig_on {
            self.own_body(focus_pos, alpha)
        } else {
            (
                fate_render::RigBody {
                    root: focus_pos,
                    boxes: Vec::new(),
                },
                Vec::new(),
            )
        };
        let mut cam: Camera = match (self.mode, focus) {
            _ if turntable.is_some() => turntable.expect("checked"),
            (CameraMode::Chase, Some(t)) => {
                // Keep the camera out of buildings and terrain (playtest
                // finding 12): sweep a clearance sphere from the target
                // towards the camera against world geometry only, so the
                // vehicle, cargo and debris do not pull it in.
                use fate_sim::PhysicsWorld as _;
                let physics = self.app.world.get_resource::<fate_game::physics::Physics>();
                let ball = fate_sim::Shape::Ball(CHASE_CLEARANCE_M);
                let filter = fate_sim::QueryFilter {
                    groups: fate_sim::CollisionGroups::new(
                        fate_sim::groups::ALL,
                        fate_sim::groups::TERRAIN,
                    ),
                    exclude_body: None,
                    exclude_sensors: true,
                    exclude_fixed: false,
                };
                let on = self.chase_collision;
                self.chase
                    .update_occluded(t.pos, t.rot, dt as f32, |from, dir, len| {
                        if !on {
                            return None;
                        }
                        let world = &physics?.world;
                        // Step past the host's own colliders: a machine built
                        // like world geometry is in the TERRAIN group.
                        let mut start = 0.0;
                        for _ in 0..HOST_SWEEP_STEPS {
                            let hit = world.shape_cast(
                                &ball,
                                from + dir * start,
                                fate_core::Quat::IDENTITY,
                                dir,
                                len - start,
                                filter,
                            )?;
                            if !host_bodies.contains(&hit.body) {
                                return Some(start + hit.toi);
                            }
                            start += hit.toi + HOST_SWEEP_STEP_M;
                            if start >= len {
                                return None;
                            }
                        }
                        None
                    })
            }
            (CameraMode::Orbit, Some(_)) if self.orbit_framed => {
                // The player's orbit view is the aim rig (FATE-158): the
                // player turns the line of fire and the camera moves round
                // the reticle, never with the own vehicle in the way.
                self.orbit_rig_camera(&own.0, dt as f32)
            }
            (_, f) => {
                if let Some(t) = f.filter(|_| !self.orbit_free) {
                    self.orbit.target = t.pos;
                }
                self.orbit.camera()
            }
        };
        // A cutscene owns the camera (FATE-37).
        // Scenes without a floating origin (the test scenes) sit at zero.
        let origin = self
            .app
            .world
            .get_resource::<fate_core::WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let shot = match &self.preview {
            Some(p) => Some(p.frame.shot_local(&origin, p.timeline.camera_at(p.t))),
            None => mission::cutscene_shot(&self.app.world, alpha),
        };
        let (rw, rh) = r.size();
        let aspect = rw as f32 / rh.max(1) as f32;
        if self.photo.active {
            self.photo.apply_to_optics(r.optics_mut());
            cam = self.photo.camera(aspect);
        } else if let Some(s) = shot {
            cam.eye = s.pos;
            cam.target = s.look_at;
            cam.up = fate_core::Vec3::Y;
            cam.fov_y = s.fov_deg.to_radians();
            r.set_optics_mode(fate_render::OpticsMode::Cutscene);
            r.optics_mut()
                .set_focus_target((s.look_at - s.pos).length().clamp(1.0, 200.0));
        } else {
            r.optics_mut()
                .set_focus_target((cam.target - cam.eye).length().clamp(1.0, 200.0));
        }
        self.last_camera = cam;
        self.feed_audio(&cam);
        self.aim = (cam.target - cam.eye).normalize_or_zero();
        self.last_eye = cam.eye;
        // Far chunks in view load first (FATE-128).
        if let Some(mut t) = self
            .app
            .world
            .get_resource_mut::<fate_game::terrain::Terrain>()
        {
            let f = fate_core::Vec2::new(self.aim.x, self.aim.z);
            t.residency.view_dir = (f.length() > 1e-3).then(|| f.normalize());
        }
        {
            let (w, h) = r.size();
            let aspect = w as f32 / h.max(1) as f32;
            let player_v = self.vehicle().map(|v| v.entity);
            self.aim_hud
                .update(&self.app.world, &cam, aspect, dt as f32, player_v);
        }
        let cuts = if own.1.is_empty() {
            self.see_through = [0.0; 2];
            [fate_render::SeeThrough::default(); 2]
        } else {
            let (w, h) = r.size();
            let aspect = w as f32 / h.max(1) as f32;
            self.update_see_through(&cam, &own.0, aspect, h as f32, dt as f32)
        };

        drop(p);
        FrameView {
            alpha,
            tick,
            root,
            own,
            cam,
            origin,
            cuts,
        }
    }

    /// Every tracked body outside a part group, treads and wheels turning.
    pub(super) fn draw_bodies(&mut self, f: &mut Frame, own: &[Entity], alpha: f32) {
        // Each tread runs on at its track's speed (FATE-135).
        let dt = self.frame_dt;
        let mut tq = self
            .app
            .world
            .query::<(&mut Treads, &fate_game::excavator::Excavator)>();
        for (mut tr, x) in tq.iter_mut(&mut self.app.world) {
            for (s, v) in tr.scroll_m.iter_mut().zip(x.tracks) {
                *s += v * dt;
            }
        }
        let look = &fate_game::excavator::ExcavatorRules::builtin().treads;
        let mut q = self.app.world.query_filtered::<(
            Entity,
            &Transform,
            &PrevTransform,
            &Visual,
            Option<&Treads>,
            Has<HiddenWhileAttached>,
            Has<fate_game::vehicle::PartOf>,
        ), Without<GroupMember>>();
        for (e, cur, prev, vis, treads, hidden, attached) in q.iter(&self.app.world) {
            if hidden && attached {
                continue;
            }
            // The own vehicle draws see-through (FATE-158).
            f.see_through(own.contains(&e));
            let t = interp(&prev.0, cur, alpha);
            let body = Mat4::from_rotation_translation(t.rot, t.pos);
            for (k, (mesh, mat, local)) in vis.0.iter().enumerate() {
                match treads.and_then(|tr| tr.track.get(k).copied().flatten().map(|i| (tr, i))) {
                    Some(_) if !self.draw_treads => {}
                    Some((tr, i)) => f.draw_tread(
                        *mesh,
                        *mat,
                        body * *local,
                        fate_render::Tread {
                            scroll_m: tr.scroll_m[i.min(1)],
                            pitch_m: look.pitch_m,
                            groove: look.groove,
                            flatten: look.flatten,
                            plate: look.plate,
                            axis: look.axis,
                        },
                    ),
                    None => match treads.and_then(|tr| {
                        tr.wheel
                            .get(k)
                            .copied()
                            .flatten()
                            .map(|(i, rad)| (tr, i, rad))
                    }) {
                        // Rolling forward: the wheel's top moves forward (-z),
                        // a negative turn about +x.
                        Some((tr, i, rad)) => f.draw(
                            *mesh,
                            *mat,
                            body * *local * Mat4::from_rotation_x(-tr.scroll_m[i.min(1)] / rad),
                        ),
                        None => f.draw(*mesh, *mat, body * *local),
                    },
                }
            }
        }
    }

    /// The art vehicles' part groups: turret angles, dents, see-through.
    pub(super) fn draw_groups(
        &mut self,
        r: &mut Renderer,
        f: &mut Frame,
        own: &[Entity],
        alpha: f32,
    ) {
        // Each weapon part's turret angles (FATE-49), for its yoke and gun.
        let mut aim: std::collections::BTreeMap<Entity, (f32, f32)> = Default::default();
        if let (Some(arms), Some(vs)) = (
            self.app
                .world
                .get_resource::<fate_game::weapons::Armaments>(),
            self.app
                .world
                .get_resource::<fate_game::vehicle::Vehicles>(),
        ) {
            for (ve, arm) in &arms.0 {
                if let Some(entry) = vs.0.iter().find(|v| v.entity == *ve) {
                    for m in &arm.mounts {
                        if let Some(pe) = entry.parts.get(m.part) {
                            aim.insert(*pe, (m.yaw, m.pitch));
                        }
                    }
                }
            }
        }
        f.see_through(false);
        let mut gq = self.app.world.query::<&VehicleGroup>();
        for g in gq.iter(&self.app.world) {
            f.see_through(
                own.contains(&g.frame) || g.members.iter().any(|(e, ..)| own.contains(e)),
            );
            let body = |e: Entity| {
                shown(&self.app.world, e, alpha)
                    .map(|t| Mat4::from_rotation_translation(t.rot, t.pos))
            };
            let Some(frame) = body(g.frame) else { continue };
            let whole = g.members.iter().all(|(e, ..)| {
                self.app
                    .world
                    .get::<fate_game::vehicle::DebrisOf>(*e)
                    .is_none()
            });
            let poses: Vec<Mat4> = g
                .members
                .iter()
                .enumerate()
                .map(|(k, (e, rel, ..))| {
                    let local = match g.turrets.get(k).copied().flatten() {
                        Some(tu) => aim
                            .get(&tu.part)
                            .map_or(*rel, |(yaw, pitch)| tu.pose(*yaw, *pitch)),
                        None => *rel,
                    };
                    body(*e).unwrap_or(frame) * local
                })
                .collect();
            // Dents (FATE-31): each dented part's dents in world space, one
            // slot per part, shared by its meshes.
            let mut dent_tags: Vec<(Entity, f32)> = Vec::new();
            let mut tags = Vec::with_capacity(g.members.len());
            for (e, ..) in &g.members {
                if let Some((_, t)) = dent_tags.iter().find(|(x, _)| x == e) {
                    tags.push(*t);
                    continue;
                }
                let tag = match (
                    self.app.world.get::<fate_game::damage::DentMap>(*e),
                    body(*e),
                ) {
                    (Some(m), Some(b)) if self.dents => {
                        // The damage code records each dent on the panel's
                        // skin (FATE-122), part-local; into world space.
                        let world: Vec<_> = m
                            .dents
                            .iter()
                            .filter(|d| d.depth > 0.0)
                            .map(|d| (b.transform_point3(d.pos), d.depth))
                            .collect();
                        f.dents(&world)
                    }
                    _ => 0.0,
                };
                dent_tags.push((*e, tag));
                tags.push(tag);
            }
            if whole {
                f.draw_parts_dented(g.group, frame * g.frame_inv, &poses, &tags, g.fade);
            } else {
                for (k, (((_, _, mesh, mat), pose), tag)) in
                    g.members.iter().zip(&poses).zip(&tags).enumerate()
                {
                    let mesh = if *tag > 0.0 {
                        r.ensure_part_dent_mesh(g.group, k)
                    } else {
                        *mesh
                    };
                    f.draw_dented(mesh, *mat, *pose, *tag);
                }
            }
        }
        f.see_through(false);
    }

    /// The VFX prewarm's next state (FATE-37): textures, event effects and
    /// pipelines a budgeted slice at a time.
    pub(super) fn warm_vfx(&mut self, r: &mut Renderer) -> VfxWarm {
        match self.vfx_warm {
            VfxWarm::FirstFrame => VfxWarm::Warming,
            VfxWarm::Warming => {
                // The meteor-strike's baked textures stream in like the
                // vehicle models; hand each over once it is here.
                for kind in fate_render::vfx::meteor::MeteorTexture::ALL {
                    if self.vfx_textures_given.contains(&kind) {
                        continue;
                    }
                    match assets::file(kind.asset_path()) {
                        assets::Fetch::Ready(bytes) => {
                            r.provide_vfx_texture(kind, bytes.to_vec());
                            self.vfx_textures_given.push(kind);
                        }
                        assets::Fetch::Failed => self.vfx_textures_given.push(kind),
                        assets::Fetch::Pending => {}
                    }
                }
                let budget = f64::from(fate_render::GraphicsTable::builtin().vfx_prewarm_ms);
                // On the web, within the frame's streaming deadline: a
                // frame with nothing left builds nothing (FATE-65).
                #[cfg(target_arch = "wasm32")]
                let budget = stream_budget(budget);
                let t0 = clock_ms();
                // The event table's effects load (parse) one a frame as
                // their geometry arrives (FATE-132: it streams too).
                let loaded = budget > 0.0 && self.vfx.preload_events();
                // Pipelines too only in the browser, where they compile off
                // the main thread.
                // The parse counts against the same budget.
                let left = (budget - (clock_ms() - t0)).max(0.0);
                let warm = budget > 0.0
                    && r.prewarm_vfx(&self.vfx, clock_ms, left, cfg!(target_arch = "wasm32"));
                let done = loaded && warm;
                self.vfx_warm_max_ms = self.vfx_warm_max_ms.max(clock_ms() - t0);
                if done {
                    self.vfx_warm_done_ms = Some(clock_ms());
                    VfxWarm::Done
                } else {
                    VfxWarm::Warming
                }
            }
            VfxWarm::Done => VfxWarm::Done,
        }
    }

    /// The stats overlay and the vehicle-models loading line.
    pub(super) fn draw_overlay(&self, r: &Renderer, f: &mut Frame, tick: Tick, status: &str) {
        let fps = if self.frame_ms > 0.0 {
            1e3 / self.frame_ms
        } else {
            0.0
        };
        let st = r.stats();
        let gpu = st
            .gpu_total_ms()
            .map_or(String::new(), |ms| format!("  GPU {ms:.2} MS"));
        let text = format!(
            "FATE  {}  {:.1} MS  {:.0} FPS  MSAA {}X  {}\nDRAWS {}  TRIS {}K  PARTICLES {}{gpu}\n{}  TICK {}  {}",
            r.backend(),
            self.frame_ms,
            fps,
            r.msaa_samples(),
            r.preset().name().to_uppercase(),
            st.draw_calls,
            st.triangles / 1000,
            st.particles,
            self.scenario,
            tick.0,
            match (&self.terrain, &self.game_terrain, &self.net) {
                #[cfg(any(
                    not(target_arch = "wasm32"),
                    debug_assertions,
                    feature = "net-diagnostics"
                ))]
                (_, _, Some(n)) => format!("{status}\n{}", n.overlay()),
                #[cfg(all(
                    target_arch = "wasm32",
                    not(debug_assertions),
                    not(feature = "net-diagnostics")
                ))]
                (_, _, Some(n)) => match &n.closed {
                    Some(reason) => format!("{status}\nclosed: {reason}"),
                    None => status.to_string(),
                },
                (Some(t), _, _) => format!("{status}\n{}", t.status()),
                (_, Some(g), _) => format!("{status}\n{}", g.status(&self.app)),
                _ => status.to_string(),
            }
        );
        let text = match self.inventory_grams() {
            Some(g) => format!("{text}\nINV {:.1} KG", g as f64 / 1000.0),
            None => text,
        };
        if self.show_overlay {
            f.text(12.0, 12.0, 2.0, &text);
        }
        // Vehicle models still streaming in (FATE-119): their parts draw in
        // primer grey until then.
        let waiting = assets::pending_models() + showcase::preparing();
        if waiting > 0 {
            // Centred below the compass and the cutscene letterbox's top
            // bar (the 5 × 7 font is 12 px a character at scale 2).
            let (w, h) = r.size();
            let line = format!("LOADING VEHICLE MODELS ({waiting})");
            f.text(
                (w as f32 - line.len() as f32 * 12.0) * 0.5,
                h as f32 * 0.12 + 12.0,
                2.0,
                &line,
            );
        }
    }
}
