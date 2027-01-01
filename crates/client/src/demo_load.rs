//! Loading a scene: the start cut into frame-sized steps ([`SceneLoad`]), the
//! whole-scene constructors and the terrain scenes.

use super::*;

pub(super) const PAINT: [[f32; 3]; 6] = [
    [0.80, 0.30, 0.06],
    [0.10, 0.36, 0.70],
    [0.75, 0.62, 0.10],
    [0.20, 0.55, 0.25],
    [0.62, 0.16, 0.30],
    [0.45, 0.47, 0.50],
];

/// A scene being built (FATE-65): what [`Demo::with_mode`] does in one go,
/// in steps, so that the web client can load it behind its title menu a few
/// milliseconds per frame. Whatever the slices, the steps and their order are
/// the same.
pub struct SceneLoad {
    pub(super) id: String,
    pub(super) seed: u64,
    pub(super) play: bool,
    pub(super) app: App,
    pub(super) stage: LoadStage,
    pub(super) scenario: Option<Box<dyn scenarios::Scenario>>,
    pub(super) view: scenarios::SceneView,
    pub(super) focus: Option<Entity>,
    pub(super) tints: std::collections::BTreeMap<[u8; 3], MaterialId>,
    /// The match on the network it joins (FATE-57), if any.
    pub(super) net: Option<NetSession>,
    /// What drives it instead of its script, if not the player (FATE-64).
    pub(super) custom: Option<Install>,
    /// Time spent on the simulation's scene, the vehicles and props, and the
    /// terrain meshes, ms.
    pub(super) spent: [f64; 3],
}

/// What [`SceneLoad`] does next.
pub(super) enum LoadStage {
    /// The simulation's scene.
    Build(Option<Box<dyn scenarios::BuildSteps>>),
    /// The bodies still without a mesh.
    Bodies(Box<BodyMeshes>),
    Vehicles,
    /// The simulation's schedule, on the web: natively the first tick does it.
    #[cfg(target_arch = "wasm32")]
    Schedule,
    /// The terrain near the view; `None` in a scene without any.
    Terrain(Option<Box<terrain_view::GameTerrainView>>),
    /// Not one of the scenario registry's: [`Demo::with_mode`] makes it.
    #[cfg(target_arch = "wasm32")]
    Other,
}

/// The bodies to make meshes for, and the materials they share.
pub(super) struct BodyMeshes {
    pub(super) left: std::vec::IntoIter<(Entity, BodyShapes, Option<Tint>)>,
    pub(super) art_parts: std::collections::BTreeSet<Entity>,
    pub(super) ground: MaterialId,
    pub(super) rubber: MaterialId,
    pub(super) primer: MaterialId,
    pub(super) paints: Vec<MaterialId>,
    pub(super) painted: usize,
}

impl SceneLoad {
    /// Scene `id`; [`Demo::with_mode`] says what the others mean.
    #[cfg(target_arch = "wasm32")]
    pub fn new(id: &str, seed: u64, play: bool) -> Result<Self, String> {
        // A registered scenario with one of these prefixes (`world.sandbox`,
        // FATE-128) loads as a scenario.
        let other = ["terrain.", "world.", "vfx."]
            .iter()
            .any(|p| id.starts_with(p))
            && fate_game::scenarios::make(id).is_none();
        if other || id == "render.showcase" {
            return Ok(Self::at(id, seed, play, LoadStage::Other));
        }
        Self::scenario(id, seed, play)
    }

    pub(super) fn at(id: &str, seed: u64, play: bool, stage: LoadStage) -> Self {
        Self {
            id: id.to_string(),
            seed,
            play,
            app: App::new(),
            stage,
            scenario: None,
            view: Default::default(),
            focus: None,
            tints: Default::default(),
            net: None,
            custom: None,
            spent: [0.0; 3],
        }
    }

    pub(super) fn scenario(id: &str, seed: u64, play: bool) -> Result<Self, String> {
        let mut scenario = scenarios::make(id).ok_or_else(|| {
            let known: Vec<_> = scenarios::registry().iter().map(|s| s.0).collect();
            format!("unknown scene {id:?}; known: {}", known.join(", "))
        })?;
        let steps = scenario.steps(seed);
        Ok(Self {
            // How the scene frames itself (FATE-134: no per-scene table here).
            view: scenario.view(),
            scenario: Some(scenario),
            ..Self::at(id, seed, play, LoadStage::Build(steps))
        })
    }

    /// The scene of a networked match, stepped by `net`'s prediction.
    pub fn networked(id: &str, seed: u64, net: NetSession) -> Result<Self, String> {
        Ok(Self {
            net: Some(net),
            ..Self::scenario(id, seed, true)?
        })
    }

    /// All of it in one go.
    pub(super) fn whole(mut self, r: &mut Renderer) -> Result<Demo, String> {
        loop {
            if let Some(demo) = self.step(r, &fate_core::Slice::WHOLE)? {
                return Ok(demo);
            }
        }
    }

    /// Goes on until `slice` is over; the demo once the scene is built.
    pub fn step(
        &mut self,
        r: &mut Renderer,
        slice: &fate_core::Slice,
    ) -> Result<Option<Demo>, String> {
        loop {
            let t0 = clock_ms();
            let phase = match self.stage {
                LoadStage::Build(_) => 0,
                LoadStage::Bodies(_) | LoadStage::Vehicles => 1,
                #[cfg(target_arch = "wasm32")]
                LoadStage::Schedule | LoadStage::Other => 0,
                LoadStage::Terrain(_) => 2,
            };
            let demo = self.next(r, slice)?;
            self.spent[phase] += clock_ms() - t0;
            if let Some(demo) = demo {
                if phase == 2 {
                    self.log(&demo);
                }
                return Ok(Some(demo));
            }
            if slice.over() {
                return Ok(None);
            }
        }
    }

    /// One stage, or what of it fits in `slice`.
    pub(super) fn next(
        &mut self,
        r: &mut Renderer,
        slice: &fate_core::Slice,
    ) -> Result<Option<Demo>, String> {
        match &mut self.stage {
            #[cfg(target_arch = "wasm32")]
            LoadStage::Other => {
                return Demo::with_mode(r, &self.id, self.seed, self.play).map(Some);
            }
            LoadStage::Build(steps) => {
                let done = match (steps, self.scenario.as_mut()) {
                    (Some(s), _) => s.step(&mut self.app, slice),
                    (None, Some(s)) => {
                        s.build(&mut self.app, self.seed);
                        true
                    }
                    (None, None) => true,
                };
                if done {
                    self.built();
                    self.stage = LoadStage::Bodies(Box::new(self.bodies(r)));
                }
            }
            LoadStage::Bodies(l) => {
                let Some((e, b, tint)) = l.left.next() else {
                    self.stage = LoadStage::Vehicles;
                    return Ok(None);
                };
                let mut parts = Vec::new();
                for (k, (shape, iso)) in b.shapes.iter().enumerate() {
                    let Some(mesh) = MeshData::from_shape(shape) else {
                        continue;
                    };
                    let tinted = tint
                        .as_ref()
                        .and_then(|t| t.0.get(k).or(t.0.last()).copied())
                        .map(|c| tint_material(r, &mut self.tints, c));
                    let mat = match (b.kind, shape) {
                        _ if l.art_parts.contains(&e) => l.primer,
                        _ if tinted.is_some() => tinted.unwrap_or(l.ground),
                        (BodyKind::Fixed, _) => l.ground,
                        (_, Shape::Cylinder { .. }) => l.rubber,
                        _ => {
                            l.painted += 1;
                            l.paints[(l.painted - 1) % l.paints.len()]
                        }
                    };
                    let local = Mat4::from_rotation_translation(iso.rot, iso.pos);
                    parts.push((r.upload_mesh(&mesh), mat, local));
                }
                if b.kind == BodyKind::Dynamic && self.focus.is_none() {
                    self.focus = Some(e);
                }
                self.app.world.entity_mut(e).insert(Visual(parts));
            }
            LoadStage::Vehicles => {
                art_vehicles(r, &mut self.app);
                #[cfg(target_arch = "wasm32")]
                {
                    self.stage = LoadStage::Schedule;
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.look_at_terrain();
            }
            #[cfg(target_arch = "wasm32")]
            LoadStage::Schedule => {
                self.app.prepare();
                self.look_at_terrain();
            }
            LoadStage::Terrain(view) => {
                #[cfg(target_arch = "wasm32")]
                if view.is_some() && !r.prepare_terrain(slice) {
                    return Ok(None);
                }
                if let Some(v) = view.as_mut()
                    && !v.prime(r, &self.app, slice)
                {
                    return Ok(None);
                }
                let view = view.take();
                return Ok(Some(self.demo(r, view.map(|v| *v))));
            }
        }
        Ok(None)
    }

    pub(super) fn look_at_terrain(&mut self) {
        let view = terrain_view::GameTerrainView::queued(&mut self.app);
        self.stage = LoadStage::Terrain(view.map(Box::new));
    }

    /// The scene is built: who drives it, and how the rest of its terrain
    /// loads.
    pub(super) fn built(&mut self) {
        let app = &mut self.app;
        if self.play {
            app.world.init_resource::<CurrentInputs>();
            app.world.insert_resource(LiveInput::default());
            app.world
                .insert_resource(InputRecorder(InputLog::new(&self.id, self.seed)));
            // Networked, the session writes every player's inputs itself.
            if self.net.is_none() {
                app.fixed.add_systems((
                    live_inputs.in_set(fate_core::FixedPreUpdate),
                    record_hashes.after(fate_core::FixedPostUpdate),
                ));
            }
        } else if let Some(install) = self.custom.take() {
            self.scenario = None;
            install(app);
        } else if let Some(s) = self.scenario.take() {
            scenarios::script(app, s);
        }
        // On the web the rest of the 1 km terrain set loads within a time
        // budget per update; it only feeds rendering, so the simulation is
        // the same as a headless run (FATE-124).
        #[cfg(target_arch = "wasm32")]
        if let Some(mut t) = app.world.get_resource_mut::<fate_game::terrain::Terrain>() {
            t.residency.config.loads_per_update = usize::MAX;
            t.residency.config.far_budget = Some((clock_ms, WEB_LOAD_BUDGET_MS));
        }
        // Natively too (FATE-128): far loads and new columns' layers within
        // `client_budget_ms` per update, so streaming never stalls a frame.
        // Headless captures load everything, so a frame never depends on
        // how fast the machine streams.
        #[cfg(not(target_arch = "wasm32"))]
        if !showcase::WAIT_FOR_MODELS.load(std::sync::atomic::Ordering::Relaxed)
            && let Some(mut t) = app.world.get_resource_mut::<fate_game::terrain::Terrain>()
        {
            t.residency.config.far_budget =
                Some((clock_ms, fate_world::residency::client_budget().native));
        }
    }

    /// The bodies to make meshes for.
    pub(super) fn bodies(&mut self, r: &mut Renderer) -> BodyMeshes {
        let app = &mut self.app;
        let ground = r.upload_material(&MaterialDesc {
            base_color: [0.34, 0.38, 0.30, 1.0],
            roughness: 0.9,
            metallic: 0.0,
            checker: 2.0,
            ..MaterialDesc::default()
        });
        let rubber = r.upload_material(&MaterialDesc {
            base_color: [0.03, 0.03, 0.035, 1.0],
            roughness: 0.75,
            metallic: 0.0,
            checker: 0.0,
            ..MaterialDesc::default()
        });
        let paints: Vec<MaterialId> = PAINT
            .iter()
            .map(|c| {
                r.upload_material(&MaterialDesc {
                    roughness: 0.35,
                    ..MaterialDesc::solid(*c)
                })
            })
            .collect();

        // Parts drawn from a glb wait for it in flat primer grey, as their
        // render shapes (FATE-119: the glb streams in on the web).
        let primer = r.upload_material(&MaterialDesc {
            roughness: 0.8,
            ..MaterialDesc::solid(fate_render::GraphicsTable::builtin().loading_primer)
        });
        let art_parts = art_part_set(&app.world);
        let mut q = app.world.query::<(Entity, &BodyShapes, Option<&Tint>)>();
        let bodies: Vec<(Entity, BodyShapes, Option<Tint>)> = q
            .iter(&app.world)
            .map(|(e, b, t)| (e, b.clone(), t.cloned()))
            .collect();
        BodyMeshes {
            left: bodies.into_iter(),
            art_parts,
            ground,
            rubber,
            primer,
            paints,
            painted: 0,
        }
    }

    pub(super) fn log(&self, demo: &Demo) {
        let chunks = demo
            .app
            .world
            .get_resource::<fate_game::terrain::Terrain>()
            .map_or(0, |t| t.world.loaded());
        let [build, props, meshes] = self.spent;
        tracing::info!(
            "scene {} (ms): build {build:.0}, vehicles and props {props:.0}, terrain meshes {meshes:.0} ({chunks} chunks loaded)",
            self.id
        );
    }

    /// The demo, with everything built.
    pub(super) fn demo(
        &mut self,
        r: &mut Renderer,
        mut game_terrain: Option<terrain_view::GameTerrainView>,
    ) -> Demo {
        let (id, view, focus) = (self.id.as_str(), &self.view, self.focus);
        let app = std::mem::replace(&mut self.app, App::new());
        let tints = std::mem::take(&mut self.tints);
        let chase_scene = view.chase;
        // The collider tint is a debug view; the mission shows plain ground.
        if let Some(g) = game_terrain.as_mut() {
            g.tint_colliders = !view.plain_ground;
        }
        let late_material = Some(r.upload_material(&MaterialDesc {
            roughness: 0.95,
            ..MaterialDesc::solid([0.30, 0.21, 0.13])
        }));
        Demo {
            app,
            roster_cache: Default::default(),
            orbit: view
                .orbit
                .map_or_else(OrbitCamera::default, |o| OrbitCamera {
                    target: o.target,
                    yaw: o.yaw,
                    pitch: o.pitch,
                    distance: o.distance,
                }),
            mode: if chase_scene {
                CameraMode::Chase
            } else {
                CameraMode::Orbit
            },
            chase: {
                let mut c = aim_chase_camera();
                if let Some(d) = view.chase_distance {
                    c.distance = d;
                }
                if let Some(h) = view.chase_height {
                    c.height = h;
                }
                if let Some(s) = view.chase_side {
                    c.side = s;
                }
                // A scene that places its own chase view (`SceneView::chase_at`,
                // the test and showcase scenes) looks at the body, as before
                // the aim framing: the look-ahead from a tall three-quarter
                // eye cuts the vehicle off at the frame's bottom (FATE-143).
                if view.chase_distance.is_some()
                    || view.chase_height.is_some()
                    || view.chase_side.is_some()
                {
                    c.look_ahead = 0.0;
                    c.look_up = SHOWCASE_LOOK_UP_M;
                }
                c
            },
            focus: chase_scene.then_some(focus).flatten(),
            draw_treads: true,
            scenario: id.to_string(),
            lighting_clock: (id == "world.sandbox").then(Default::default),
            irradiance: fate_render::irradiance::Grid::new(if id == "world.sandbox" {
                fate_render::irradiance::Tier::sandbox_default(r.backend())
            } else {
                fate_render::irradiance::Tier::platform_default()
            }),
            persist: persist::ClientPersist::new(id),
            frame_ms: 16.7,
            aim: fate_core::Vec3::NEG_Z,
            aim_hud: Default::default(),
            terrain: None,
            game_terrain,
            foliage: Default::default(),
            roadside: Default::default(),
            ambient: Default::default(),
            trails: Default::default(),
            weather: Default::default(),
            weather_clock: None,
            decals: Default::default(),
            look: Default::default(),
            last_eye: fate_core::Vec3::ZERO,
            grass: Default::default(),
            late_material,
            showcase: None,
            vfx_view: None,
            vfx: Default::default(),
            show_overlay: true,
            turntable: None,
            dents: true,
            model_waiting: Default::default(),
            structure_models: Default::default(),
            mission_finished: false,
            tracers: Vec::new(),
            impact_fx: Default::default(),
            photo: Default::default(),
            last_camera: Camera::default(),
            frame_dt: 0.0,
            venting: Default::default(),
            vfx_warm: VfxWarm::FirstFrame,
            vfx_textures_given: Vec::new(),
            vfx_warm_done_ms: None,
            vfx_warm_max_ms: 0.0,
            chase_collision: true,
            chase_scene: None,
            orbit_framed: false,
            orbit_free: false,
            orbit_boom: None,
            see_through: [0.0; 2],
            garage_cache: Default::default(),
            art_groups: Vec::new(),
            audio: None,
            tints,
            crane_art: None,
            cues: Default::default(),
            preview: None,
            letterbox: 0.0,
            cinema: Default::default(),
            paused: false,
            net: self.net.take(),
        }
    }
}

impl Demo {
    /// Builds scenario `id` with `seed` and uploads its meshes to `r`.
    pub fn new(r: &mut Renderer, id: &str, seed: u64) -> Result<Self, String> {
        Self::with_mode(r, id, seed, false)
    }

    /// A demo of scene `id` with nothing in it: what the web client's title
    /// menu runs on while the scene loads (FATE-65).
    pub fn empty(id: &str) -> Self {
        Self {
            app: App::new(),
            roster_cache: Default::default(),
            orbit: OrbitCamera::default(),
            mode: CameraMode::Orbit,
            chase: ChaseCamera::default(),
            focus: None,
            draw_treads: true,
            scenario: id.to_string(),
            lighting_clock: (id == "world.sandbox").then(Default::default),
            irradiance: fate_render::irradiance::Grid::new(
                fate_render::irradiance::Tier::platform_default(),
            ),
            persist: persist::ClientPersist::new(id),
            frame_ms: 16.7,
            aim: fate_core::Vec3::NEG_Z,
            aim_hud: Default::default(),
            terrain: None,
            game_terrain: None,
            foliage: Default::default(),
            roadside: Default::default(),
            ambient: Default::default(),
            trails: Default::default(),
            weather: Default::default(),
            weather_clock: None,
            decals: Default::default(),
            look: Default::default(),
            last_eye: fate_core::Vec3::ZERO,
            grass: Default::default(),
            late_material: None,
            showcase: None,
            vfx_view: None,
            vfx: Default::default(),
            show_overlay: true,
            turntable: None,
            dents: true,
            model_waiting: Default::default(),
            structure_models: Default::default(),
            mission_finished: false,
            tracers: Vec::new(),
            impact_fx: Default::default(),
            photo: Default::default(),
            last_camera: Camera::default(),
            frame_dt: 0.0,
            venting: Default::default(),
            // Nothing to prewarm for.
            vfx_warm: VfxWarm::Done,
            vfx_textures_given: Vec::new(),
            vfx_warm_done_ms: None,
            vfx_warm_max_ms: 0.0,
            chase_collision: true,
            chase_scene: None,
            orbit_framed: false,
            orbit_free: false,
            orbit_boom: None,
            see_through: [0.0; 2],
            garage_cache: Default::default(),
            art_groups: Vec::new(),
            audio: None,
            tints: Default::default(),
            crane_art: None,
            cues: Default::default(),
            preview: None,
            letterbox: 0.0,
            cinema: Default::default(),
            paused: false,
            net: None,
        }
    }

    /// Like [`Demo::new`]; with `play`, the player's input drives the
    /// scenario instead of its script, and is recorded (FATE-38).
    pub fn with_mode(r: &mut Renderer, id: &str, seed: u64, play: bool) -> Result<Self, String> {
        // The client's own terrain views; a registered scenario of the same
        // prefix (`world.sandbox`, FATE-128) plays as a scenario.
        if (id.starts_with("terrain.") || id.starts_with("world."))
            && fate_game::scenarios::make(id).is_none()
        {
            return Self::terrain(r, id, seed);
        }
        if id == "render.showcase" {
            let (sc, orbit) = showcase::Showcase::new(r, seed);
            return Ok(Self {
                orbit,
                showcase: Some(sc),
                vfx_warm: VfxWarm::FirstFrame,
                ..Self::empty(id)
            });
        }
        if let Some(fx) = id.strip_prefix("vfx.") {
            let (view, orbit) =
                vfx_view::VfxView::new(r, fx).ok_or_else(|| format!("no ported effect {fx:?}"))?;
            // A dim, neutral night so effects read as they do in the library
            // previews (dark backdrop).
            let mut l = fate_render::Lighting::preset("dusk").unwrap_or_default();
            l.sky = fate_core::Vec3::new(0.012, 0.016, 0.03);
            l.horizon = fate_core::Vec3::new(0.035, 0.04, 0.055);
            l.ground = fate_core::Vec3::new(0.01, 0.01, 0.012);
            l.sun_color *= 0.25;
            l.fog_density = 0.0;
            l.height_fog.0 = 0.0;
            r.lighting = l;
            return Ok(Self {
                app: App::new(),
                roster_cache: Default::default(),
                orbit,
                mode: CameraMode::Orbit,
                chase: ChaseCamera::default(),
                focus: None,
                draw_treads: true,
                scenario: id.to_string(),
                lighting_clock: (id == "world.sandbox").then(Default::default),
                irradiance: fate_render::irradiance::Grid::new(
                    fate_render::irradiance::Tier::platform_default(),
                ),
                persist: persist::ClientPersist::new(id),
                frame_ms: 16.7,
                aim: fate_core::Vec3::NEG_Z,
                aim_hud: Default::default(),
                terrain: None,
                game_terrain: None,
                foliage: Default::default(),
                roadside: Default::default(),
                ambient: Default::default(),
                trails: Default::default(),
                weather: Default::default(),
                weather_clock: None,
                decals: Default::default(),
                look: Default::default(),
                last_eye: fate_core::Vec3::ZERO,
                grass: Default::default(),
                late_material: None,
                showcase: None,
                vfx_view: Some(view),
                vfx: Default::default(),
                show_overlay: true,
                turntable: None,
                dents: true,
                model_waiting: Default::default(),
                structure_models: Default::default(),
                mission_finished: false,
                tracers: Vec::new(),
                impact_fx: Default::default(),
                photo: Default::default(),
                last_camera: Camera::default(),
                frame_dt: 0.0,
                venting: Default::default(),
                vfx_warm: VfxWarm::FirstFrame,
                vfx_textures_given: Vec::new(),
                vfx_warm_done_ms: None,
                vfx_warm_max_ms: 0.0,
                chase_collision: true,
                chase_scene: None,
                orbit_framed: false,
                orbit_free: false,
                orbit_boom: None,
                see_through: [0.0; 2],
                garage_cache: Default::default(),
                art_groups: Vec::new(),
                audio: None,
                tints: Default::default(),
                crane_art: None,
                cues: Default::default(),
                preview: None,
                letterbox: 0.0,
                cinema: Default::default(),
                paused: false,
                net: None,
            });
        }
        SceneLoad::scenario(id, seed, play)?.whole(r)
    }

    /// Like [`Demo::new`], with the systems `install` puts on the built
    /// scenario driving it instead of its script: the replay viewer's
    /// playback (FATE-64).
    pub fn with_install(
        r: &mut Renderer,
        id: &str,
        seed: u64,
        install: Install,
    ) -> Result<Self, String> {
        SceneLoad {
            custom: Some(install),
            ..SceneLoad::scenario(id, seed, false)?
        }
        .whole(r)
    }

    /// A networked match (FATE-57 part 3): scenario `id` with `seed`, as the
    /// server built it, stepped by `net`'s prediction from the player's live
    /// input.
    pub fn networked(
        r: &mut Renderer,
        id: &str,
        seed: u64,
        net: NetSession,
    ) -> Result<Self, String> {
        SceneLoad::networked(id, seed, net)?.whole(r)
    }

    /// A terrain-only scene (FATE-26, FATE-27): the test terrain around the
    /// origin, streamed by residency and meshed on the job pool.
    pub(super) fn terrain(r: &mut Renderer, id: &str, seed: u64) -> Result<Self, String> {
        use fate_core::Vec3;
        // Rings smaller than the game's (256/512/1,024 m) keep the demo light
        // until the terrain shader and culling land (FATE-30).
        let small = [96.0, 192.0, 384.0];
        let g = fate_world::worldgen::Generator::new(seed);
        let abs = |w: fate_core::WorldPos| w.chunk.as_vec3() * fate_core::CHUNK_SIZE + w.local;
        let ford = abs(g.ford());
        let settle = abs(g.settlement());
        let road_yaw = (-settle.x).atan2(-settle.z);
        let (sx, sz) = terrain_view::TerrainView::SHOWCASE;
        // (focus x, z), camera yaw, pitch, distance, LOD tint, dig.
        let (at, yaw, pitch, distance, tint, dig) = match id {
            // The Dead Town and its surroundings.
            "terrain.test" => ((0.0, 0.0), 0.75, 0.5, 260.0, false, None),
            // Close on the crater, the trench and the rock pile.
            "terrain.crater" => ((sx, sz + 14.0), 0.35, 0.55, 32.0, false, None),
            // High above, chunks tinted by LOD: blue 0, green 1, orange 2.
            "terrain.lod" => ((0.0, 0.0), 0.3, 1.1, 480.0, true, None),
            // A shovel dig every 6 frames on the town's roads, with
            // edit-to-screen latency.
            "terrain.dig" => ((6.0, 6.0), 0.5, 0.6, 34.0, false, Some(6)),
            // The Dead Town up close: roads, houses, the gas station, wrecks.
            "world.spawn" => ((0.0, 0.0), 0.65, 0.62, 120.0, false, None),
            // The ford on the settlement road, looking along the road.
            "world.ford" => ((ford.x, ford.z), road_yaw + 0.5, 0.32, 55.0, false, None),
            // The settlement site at the end of the dirt road.
            "world.settlement" => ((settle.x, settle.z), road_yaw, 0.45, 110.0, false, None),
            _ => {
                return Err(format!(
                    "unknown scene {id:?}; terrain scenes: terrain.test, terrain.crater, terrain.lod, terrain.dig, world.spawn, world.ford, world.settlement"
                ));
            }
        };
        let rings = small;
        if tint {
            // Thin the fog so the LOD rings stay visible from above.
            r.lighting.fog_density = 0.0004;
            r.lighting.height_fog.0 = 0.0;
        }
        let mut view = terrain_view::TerrainView::new(seed, at, rings, tint, dig);
        view.prime(r);
        let o = view.origin_offset();
        let orbit = OrbitCamera {
            target: Vec3::new(at.0, view.ground(at.0, at.1), at.1) - o,
            yaw,
            pitch,
            distance,
        };
        Ok(Self {
            app: App::new(),
            roster_cache: Default::default(),
            orbit,
            mode: CameraMode::Orbit,
            chase: ChaseCamera::default(),
            focus: None,
            draw_treads: true,
            scenario: id.to_string(),
            lighting_clock: (id == "world.sandbox").then(Default::default),
            irradiance: fate_render::irradiance::Grid::new(
                fate_render::irradiance::Tier::platform_default(),
            ),
            persist: persist::ClientPersist::new(id),
            frame_ms: 16.7,
            aim: fate_core::Vec3::NEG_Z,
            aim_hud: Default::default(),
            terrain: Some(view),
            game_terrain: None,
            foliage: Default::default(),
            roadside: Default::default(),
            ambient: Default::default(),
            trails: Default::default(),
            weather: Default::default(),
            weather_clock: None,
            decals: Default::default(),
            look: Default::default(),
            last_eye: fate_core::Vec3::ZERO,
            grass: Default::default(),
            late_material: None,
            showcase: None,
            vfx_view: None,
            vfx: Default::default(),
            show_overlay: true,
            turntable: None,
            dents: true,
            model_waiting: Default::default(),
            structure_models: Default::default(),
            mission_finished: false,
            tracers: Vec::new(),
            impact_fx: Default::default(),
            photo: Default::default(),
            last_camera: Camera::default(),
            frame_dt: 0.0,
            venting: Default::default(),
            vfx_warm: VfxWarm::FirstFrame,
            vfx_textures_given: Vec::new(),
            vfx_warm_done_ms: None,
            vfx_warm_max_ms: 0.0,
            chase_collision: true,
            chase_scene: None,
            orbit_framed: false,
            orbit_free: false,
            orbit_boom: None,
            see_through: [0.0; 2],
            garage_cache: Default::default(),
            art_groups: Vec::new(),
            audio: None,
            tints: Default::default(),
            crane_art: None,
            cues: Default::default(),
            preview: None,
            letterbox: 0.0,
            cinema: Default::default(),
            paused: false,
            net: None,
        })
    }
}
