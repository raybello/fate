//! The demo shared by both clients: a scenario from `fate-game` stepped
//! through [`App::run_frame`] and drawn with render interpolation, the
//! terrain scenes, and `render.showcase` (FATE-30). Art vehicles draw their
//! textured glb parts as an instanced part group with distance LOD.
//!
//! `fate-client-native` compiles this same file (`#[path]`), so the web and
//! native demos cannot drift apart. It moves into a shared client crate if it
//! grows past a demo.

use bevy_ecs::prelude::*;
use fate_core::{
    App, CurrentInputs, FrameTime, InputFrame, InputLog, Mat4, PrevTransform, Tick, Transform,
    interp,
};
use fate_game::items::Inventory;
use fate_game::mission;
use fate_game::physics::{BodyShapes, Tint};
use fate_game::save::SaveStore;
use fate_game::scenarios;
use fate_render::{
    Camera, ChaseCamera, Frame, MaterialDesc, MaterialId, MeshData, MeshId, OrbitCamera,
    PartGroupId, Renderer,
};
use fate_sim::{BodyKind, Isometry, Shape};

#[path = "activity_view.rs"]
pub mod activity_view;
#[path = "ambient_view.rs"]
pub mod ambient_view;
#[path = "assets.rs"]
pub mod assets;
#[path = "cue_view.rs"]
pub mod cue_view;
#[path = "demo_aim.rs"]
mod demo_aim;
#[path = "demo_audio.rs"]
mod demo_audio;
#[path = "demo_budget.rs"]
mod demo_budget;
#[path = "demo_camera.rs"]
mod demo_camera;
#[path = "demo_cinema.rs"]
mod demo_cinema;
#[path = "demo_draw.rs"]
mod demo_draw;
#[path = "demo_hud.rs"]
mod demo_hud;
#[path = "demo_load.rs"]
mod demo_load;
#[path = "demo_net.rs"]
mod demo_net;
#[path = "demo_saves.rs"]
mod demo_saves;
#[path = "demo_stations.rs"]
mod demo_stations;
#[path = "demo_vehicles.rs"]
mod demo_vehicles;
#[path = "foliage_view.rs"]
pub mod foliage_view;
#[path = "game_ui.rs"]
pub mod game_ui;
#[path = "garage_roster.rs"]
pub mod garage_roster;
#[path = "garage_view.rs"]
pub mod garage_view;
#[path = "map_view.rs"]
pub mod map_view;
#[path = "online.rs"]
pub mod online;
#[path = "persist.rs"]
pub mod persist;
#[path = "roadside_view.rs"]
pub mod roadside_view;
#[path = "showcase.rs"]
pub mod showcase;
#[path = "solo_meta.rs"]
pub mod solo_meta;
#[path = "stats.rs"]
pub mod stats;
#[path = "terrain_view.rs"]
pub mod terrain_view;
#[path = "vfx_view.rs"]
pub mod vfx_view;
#[path = "workbench_view.rs"]
pub mod workbench_view;

use demo_aim::*;
pub use demo_budget::*;
pub use demo_camera::*;
pub use demo_cinema::*;
use demo_draw::*;
// The native client builds whole scenes and never names `SceneLoad`.
#[allow(unused_imports)]
pub use demo_load::*;
pub use demo_net::*;
use demo_vehicles::*;

/// The meshes that draw one tracked body, each with its body-local offset.
#[derive(Component)]
struct Visual(Vec<(MeshId, MaterialId, Mat4)>);

/// Where the VFX prewarm is (FATE-37).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum VfxWarm {
    /// The first frame has not been drawn.
    FirstFrame,
    /// Building, a slice per frame.
    Warming,
    /// Everything the event table can start is built.
    Done,
}

fn iso_mat(i: &Isometry) -> Mat4 {
    Mat4::from_rotation_translation(i.rot, i.pos)
}

/// The chase look-at height above the body in scenes with their own chase
/// view (the framing before FATE-143's aim look-ahead), m.
const SHOWCASE_LOOK_UP_M: f32 = 0.8;

/// Systems installed on a built scenario, in place of its script.
pub type Install = Box<dyn FnOnce(&mut App)>;

/// A running demo scene.
pub struct Demo {
    /// The ECS app stepping the scenario.
    pub app: App,
    /// The garage roster's last view (FATE-98).
    roster_cache: garage_roster::ViewCache,
    /// Orbit controller, used in [`CameraMode::Orbit`].
    pub orbit: OrbitCamera,
    /// Current camera mode.
    pub mode: CameraMode,
    /// Chase camera controller (exposed for headless aiming captures, FATE-143).
    pub chase: ChaseCamera,
    /// The scene's chase distance and height while a possessed host's
    /// camera (`data/chase_camera.ron`) replaces them; `None` otherwise.
    chase_scene: Option<(f32, f32)>,
    /// The orbit view is the player's (switched to with the camera key):
    /// it keeps the chase view's aim framing (FATE-158). Scenes and
    /// captures that set the orbit themselves leave it off.
    pub orbit_framed: bool,
    /// The share of the orbit rig's boom shown (FATE-158): cut in at once
    /// when the world or the ground comes in, let back out smoothly.
    orbit_boom: Option<f32>,
    /// How far the own vehicle is faded round the reticle and round the
    /// locked target, 0..1 (FATE-158, eased).
    see_through: [f32; 2],
    pub(crate) focus: Option<Entity>,
    /// Draw tread meshes (FATE-135); off, they are left out as before the
    /// tread nodes were drawn (for the tread capture's cost comparison).
    pub(crate) draw_treads: bool,
    scenario: String,
    pub(crate) lighting_clock: Option<fate_render::day_night::Clock>,
    irradiance: Option<fate_render::irradiance::Grid>,
    /// The save, the solo store and the world store (FATE-136).
    persist: persist::ClientPersist,
    frame_ms: f64,
    /// The camera's forward on the last drawn frame: where the player aims
    /// the weapons (FATE-49).
    aim: fate_core::Vec3,
    /// Client-side aim ray, enemy lock/nameplates and floating damage numbers
    /// (FATE-143).
    aim_hud: AimHudTracker,
    /// The terrain of `terrain.*` scenes.
    pub terrain: Option<terrain_view::TerrainView>,
    /// The game's terrain, in scenarios that run it (`test.dig.drive`).
    pub game_terrain: Option<terrain_view::GameTerrainView>,
    /// The open world's foliage (FATE-128), in scenes that have it.
    pub foliage: foliage_view::FoliageView,
    /// The power cables between the open world's pylons (FATE-128).
    pub roadside: roadside_view::RoadsideView,
    /// The open world's ambient life (FATE-128): dust, leaves, birds and
    /// night glow, the client's alone.
    pub ambient: ambient_view::AmbientView,
    /// Last frame's camera eye, local (foliage gathers around it).
    last_eye: fate_core::Vec3,
    /// The open world's grass (FATE-128).
    pub grass: foliage_view::GrassView,
    /// Material for bodies spawned after the scene started (soil clumps).
    late_material: Option<MaterialId>,
    /// The `render.showcase` scene.
    pub showcase: Option<showcase::Showcase>,
    /// A `vfx.<id>` scene.
    pub vfx_view: Option<vfx_view::VfxView>,
    /// Effects from game `VfxEvent`s.
    pub vfx: fate_render::vfx::VfxManager,
    /// Building the scene's effects ahead of their first use (FATE-37).
    vfx_warm: VfxWarm,
    /// The baked meteor textures handed to the renderer (or failed).
    vfx_textures_given: Vec<fate_render::vfx::meteor::MeteorTexture>,
    /// For reports: when the VFX prewarm finished ([`clock_ms`]).
    pub vfx_warm_done_ms: Option<f64>,
    /// For reports: the VFX prewarm's longest frame, ms.
    pub vfx_warm_max_ms: f64,
    /// Draw the text overlay (off for captures).
    pub show_overlay: bool,
    /// The garage screen's camera, while it is open.
    pub turntable: Option<Turntable>,
    /// Draw panel dents (FATE-31); off only for before/after captures.
    pub dents: bool,
    /// Vehicles shown last frame without their glb yet (FATE-119): their
    /// part group fades in from primer when it arrives.
    model_waiting: std::collections::BTreeSet<Entity>,
    /// The impact-frame pass events trigger (FATE-49).
    impact_fx: fate_render::vfx::impact::ImpactFrame,
    /// Interactive Photo Mode (free camera, focal length & f-stop sliders, hide HUD).
    pub photo: fate_render::PhotoMode,
    /// Last rendered camera pose (used to seed Photo Mode on entry).
    pub last_camera: Camera,
    /// Real seconds of the frame being built.
    frame_dt: f32,
    /// Tracer effects (FATE-49), one per tracer round in flight, reused,
    /// with where each one's round was last frame.
    tracers: Vec<(fate_render::vfx::VfxHandle, Option<fate_core::Vec3>)>,
    /// Weapon parts whose gun is overheated, venting steam (FATE-49).
    venting: std::collections::BTreeSet<Entity>,
    /// Structures' glbs (FATE-98), loaded once each.
    structure_models: std::collections::BTreeMap<String, showcase::UploadedModel>,
    /// The mission completed during play since the client last asked
    /// ([`Demo::take_mission_finished`], FATE-53). A save that resumes a
    /// finished mission does not set it.
    mission_finished: bool,
    /// Keep the chase camera out of walls (playtest finding 12); off only
    /// for before/after captures.
    pub chase_collision: bool,
    /// The garage screen's stat deltas, kept between frames.
    garage_cache: garage_view::DeltaCache,
    /// Textured vehicle models by vehicle entity, to free them when a swap
    /// replaces the vehicle.
    art_groups: Vec<(Entity, PartGroupId)>,
    /// The audio mixer the platform's output pulls from (FATE-39).
    audio: Option<std::sync::Arc<std::sync::Mutex<fate_audio::Mixer>>>,
    /// Materials for [`Tint`] colours, by colour.
    tints: std::collections::BTreeMap<[u8; 3], MaterialId>,
    /// A unit cube with the rope and target-marker materials (FATE-125).
    crane_art: Option<(MeshId, MaterialId, MaterialId)>,
    /// Objective cues in the world (FATE-158): the targets, the ground
    /// rings and the dig path.
    pub cues: cue_view::CueView,
    /// `fate-tools cutscene-preview`: a timeline scrubbed over the frozen
    /// scene (FATE-37).
    pub preview: Option<CutscenePreview>,
    /// Letterbox bars, 0..1, eased in and out around cutscenes.
    letterbox: f32,
    /// The cutscene layer for the UI, updated every frame (FATE-37).
    pub cinema: fate_ui::cinema::CinemaState,
    /// Play mode with a menu open (title, pause, garage): the scene does not
    /// step, so the intro cutscene waits for Continue (FATE-37 playtest).
    pub paused: bool,
    /// A networked match (FATE-57 part 3): the scene steps under the
    /// session's prediction instead of the frame clock.
    pub net: Option<NetSession>,
}

/// Play mode (FATE-38): the player's input for the next tick.
#[derive(Resource, Default)]
pub struct LiveInput(pub InputFrame);

/// Play mode: every tick's input and the state hash every 60 ticks, for
/// `fate-sim-run --inputs`.
#[derive(Resource)]
pub struct InputRecorder(pub InputLog);

fn live_inputs(
    live: Res<LiveInput>,
    tick: Res<Tick>,
    mut inputs: ResMut<CurrentInputs>,
    mut rec: ResMut<InputRecorder>,
) {
    rec.0.record(tick.0, live.0);
    inputs.0 = vec![live.0];
}

/// Records the runner's state hash (`fate_game::sim_host::tick_hash`) every
/// 60 ticks, at the end of the tick.
fn record_hashes(world: &mut World) {
    let tick = world.resource::<Tick>().0 + 1;
    if !tick.is_multiple_of(60) {
        return;
    }
    let hash = fate_game::sim_host::tick_hash(world, tick);
    world
        .resource_mut::<InputRecorder>()
        .0
        .hashes
        .push((tick, hash));
}

impl Demo {
    /// Applies an explicit launch override. Online sessions use time sync.
    pub fn set_time(&mut self, option: fate_render::day_night::TimeOption) {
        self.lighting_clock = match option {
            fate_render::day_night::TimeOption::Preset(_) => None,
            fate_render::day_night::TimeOption::Clock(clock) => Some(clock),
        };
    }

    /// Sets the quality of the local illumination volume.
    pub fn set_irradiance(&mut self, tier: fate_render::irradiance::Tier) {
        self.irradiance = fate_render::irradiance::Grid::new(tier);
    }

    /// Debug action (FATE-32): drops the next cargo item (small crate, large
    /// crate, pipe, barrel in turn) onto the lowest free spot in the first
    /// vehicle's bed, strapped or loose.
    pub fn load_cargo(&mut self, strapped: bool) {
        const ITEMS: [&str; 4] = [
            "cargo.crate_small",
            "cargo.crate_large",
            "cargo.pipe",
            "cargo.barrel",
        ];
        let n = self
            .app
            .world
            .get_resource::<fate_game::vehicle::Vehicles>()
            .and_then(|v| {
                v.0.first()?
                    .cargo
                    .as_ref()
                    .map(|c| c.manifest.entries.len())
            })
            .unwrap_or(0);
        if let Some(mut q) = self
            .app
            .world
            .get_resource_mut::<fate_game::cargo::CargoQueue>()
        {
            q.0.push(fate_game::cargo::LoadCargo {
                vehicle: 0,
                item_id: ITEMS[n % ITEMS.len()].into(),
                at: None,
                strapped,
            });
        }
    }

    /// Play mode: the input for the next ticks.
    pub fn set_live_input(&mut self, mut f: InputFrame) {
        // Encode the converged aim point relative to the vehicle's deterministic
        // reference eye (FATE-143); fall back to direction-only while flying as
        // a spark so possession aiming keeps working unchanged.
        let flying_spark = self
            .app
            .world
            .get_resource::<fate_game::spark::SparkState>()
            .and_then(|s| s.flying.as_ref())
            .is_some();
        if !flying_spark
            && self.aim_hud.aim_target.is_some()
            && let Some(v) = self.vehicle()
            && let Some(p) = self.app.world.get_resource::<fate_game::physics::Physics>()
            && fate_sim::PhysicsWorld::body_exists(&p.world, v.assembly.root)
        {
            let st = fate_sim::PhysicsWorld::body_state(&p.world, v.assembly.root);
            let cfg = fate_game::aim::AimConfig::builtin();
            (f.aim_yaw, f.aim_pitch, f.aim_range) =
                cfg.encode_aim_input(st.pos, st.rot, self.aim_hud.aim_point);
        } else {
            (f.aim_yaw, f.aim_pitch) = fate_game::weapons::aim_angles(self.aim);
            f.aim_range = 0;
        }
        if let Some(mut l) = self.app.world.get_resource_mut::<LiveInput>() {
            l.0 = f;
        }
    }

    /// In mission scenes, whether the mission is complete (after its outro).
    pub fn mission_complete(&self) -> Option<bool> {
        self.app
            .world
            .get_resource::<mission::MissionRun>()
            .map(|r| r.complete)
    }

    /// Whether the mission completed during play since the last call (not
    /// on resuming a finished save).
    pub fn take_mission_finished(&mut self) -> bool {
        std::mem::take(&mut self.mission_finished)
    }

    /// Whether the scenario runs on live input.
    pub fn playing(&self) -> bool {
        self.app.world.contains_resource::<LiveInput>()
    }

    /// Play mode: what was recorded so far.
    pub fn input_log(&self) -> Option<InputLog> {
        self.app
            .world
            .get_resource::<InputRecorder>()
            .map(|r| r.0.clone())
    }

    /// The player's vehicle: its entry in `Vehicles` (the possessed home
    /// vehicle when the scene has possession, else the first).
    fn vehicle(&self) -> Option<&fate_game::vehicle::VehicleEntry> {
        let vs = &self
            .app
            .world
            .get_resource::<fate_game::vehicle::Vehicles>()?
            .0;
        let home = self
            .app
            .world
            .get_resource::<fate_game::possess::Possession>()
            .map(|p| p.home);
        let own = self.net.as_ref().and_then(|n| n.play.own_entity());
        own.and_then(|o| vs.iter().find(|v| v.entity == o))
            .or_else(|| home.and_then(|h| vs.iter().find(|v| v.entity == h)))
            .or_else(|| vs.first())
    }

    /// Possession (FATE-36): the current target's name, and the machine
    /// cooldown left as a fraction (0 when ready) and in seconds.
    pub fn possession_target(&self) -> (Option<String>, f32, f32) {
        let w = &self.app.world;
        let Some(p) = w.get_resource::<fate_game::possess::Possession>() else {
            return (None, 0.0, 0.0);
        };
        // While a spark flies (FATE-46) its nearest highlight is the target.
        let target = w
            .get_resource::<fate_game::spark::SparkState>()
            .and_then(|s| s.flying.as_ref())
            .map_or(p.target, |s| s.highlights.first().copied());
        let name = target.and_then(|t| {
            let d = w.get::<fate_game::possess::Possessable>(t)?;
            let n = d.def.trim_start_matches("possess.").replace('_', " ");
            let mut c = n.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect())
        });
        let tick = w.resource::<Tick>().0;
        let left = p.machine_ready_tick.saturating_sub(tick) as f32;
        // The longest machine cooldown (the forklift, a tool, has none).
        let full = fate_game::possess::library()
            .iter()
            .map(|d| d.cooldown_s)
            .fold(1.0, f32::max)
            * fate_core::TICK_HZ as f32;
        (
            name,
            (left / full).clamp(0.0, 1.0),
            left / fate_core::TICK_HZ as f32,
        )
    }

    /// How the player's vehicle stands with getting back on its wheels.
    pub fn self_right(&self) -> Option<fate_game::self_right::SelfRightStatus> {
        fate_game::self_right::status(&self.app.world, 0)
    }

    /// The player's vehicle's index in `Vehicles` (see [`Self::vehicle`]).
    fn vehicle_index(&self) -> usize {
        let e = self.vehicle().map(|v| v.entity);
        self.app
            .world
            .get_resource::<fate_game::vehicle::Vehicles>()
            .and_then(|vs| vs.0.iter().position(|v| Some(v.entity) == e))
            .unwrap_or(0)
    }

    /// The focus body's velocity along its forward axis (−Z), m/s.
    pub fn forward_speed(&self) -> f32 {
        let Some(e) = self.focus else { return 0.0 };
        let (Some(cur), Some(prev)) = (
            self.app.world.get::<Transform>(e),
            self.app.world.get::<PrevTransform>(e),
        ) else {
            return 0.0;
        };
        let v = (cur.pos - prev.0.pos) * fate_core::TICK_HZ as f32;
        v.dot(cur.rot * fate_core::Vec3::NEG_Z)
    }

    /// The mission's name when it starts with the pick of one vehicle
    /// (FATE-98, `start.choose_vehicle`): the client opens the roster's pick.
    pub fn pick_at_start(&self) -> Option<String> {
        let run = self.app.world.get_resource::<mission::MissionRun>()?;
        run.def.start.choose_vehicle.then(|| run.def.name.clone())
    }

    /// The scene's id.
    pub fn scenario(&self) -> &str {
        &self.scenario
    }

    /// Fixed ticks run so far.
    pub fn tick(&self) -> u32 {
        self.app.world.resource::<Tick>().0
    }

    /// Smoothed frame time in milliseconds.
    pub fn frame_ms(&self) -> f64 {
        self.frame_ms
    }

    /// Sets the simulation's schedule up ahead of its first tick, again after
    /// a save has added to it.
    #[cfg(target_arch = "wasm32")]
    pub fn prepare(&mut self) {
        self.app.prepare();
    }

    /// Advances real time by `dt` seconds (running whole sim ticks), then
    /// builds the frame: every body at its interpolated pose, plus the
    /// overlay with the backend, frame time and `status`. The caller passes
    /// it to [`Renderer::end_frame`] or [`Renderer::capture`].
    pub fn frame(&mut self, r: &mut Renderer, dt: f64, status: &str) -> Frame {
        self.frame_ms += (dt * 1e3 - self.frame_ms) * 0.1;
        self.frame_dt = dt as f32;
        r.update(dt as f32);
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
            net.play
                .server_tick(now_us)
                .map(fate_render::day_night::Clock::server_hour)
        } else {
            self.lighting_clock.as_mut().map(|clock| clock.advance(dt))
        };
        if let Some(hour) = hour {
            r.lighting = fate_render::day_night::sample(hour);
        }
        let p = phase("save_meta");
        self.persist.autosave(&mut self.app, dt);
        // The store answers this frame's requests; the replies arrive at the
        // start of the next tick (FATE-136).
        self.persist.drain(&mut self.app);
        drop(p);
        let p = phase("props_vfx");
        // Sliced glb preparation (single-threaded web build, FATE-131).
        #[cfg(target_arch = "wasm32")]
        showcase::pump(clock_ms, stream_budget(2.5));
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
            {
                let _p = fate_core::prof::span("foliage gather");
                self.foliage.frame(r, &self.app, eye);
            }
            let _p = fate_core::prof::span("grass gather");
            self.grass.frame(r, &self.app, eye);
            drop(_p);
            let _p = fate_core::prof::span("roadside and ambient gather");
            self.roadside.frame(r, &self.app, eye);
            self.ambient.frame(r, &self.app, eye, dt);
        }
        drop(p);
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
        let p = phase("camera");
        let alpha = self.app.world.resource::<FrameTime>().alpha;
        let tick = *self.app.world.resource::<Tick>();

        let shown = |world: &World, e: Entity| {
            let cur = world.get::<Transform>(e)?;
            let prev = world.get::<PrevTransform>(e)?;
            Some(interp(&prev.0, cur, alpha))
        };
        let focus = self.focus.and_then(|e| shown(&self.app.world, e));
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
            root.and_then(|e| shown(&self.app.world, e)),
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
                if let Some(t) = f {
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
        let _p = phase("draw_list");
        let mut f = r.begin_frame(&cam);
        f.see_through_circles(cuts);
        if let Some(probes) = &mut self.irradiance
            && let Some(physics) = self.app.world.get_resource::<fate_game::physics::Physics>()
        {
            use fate_sim::PhysicsWorld as _;
            let focus = cam.eye;
            let filter = fate_sim::QueryFilter {
                groups: fate_sim::CollisionGroups::new(
                    fate_sim::groups::ALL,
                    fate_sim::groups::TERRAIN,
                ),
                ..Default::default()
            };
            probes.shade(&mut f, focus, origin, |pos, dir, length| {
                physics
                    .world
                    .raycast(pos, dir, length, filter)
                    .map(|hit| hit.toi)
            });
        }
        if r.lighting.headlight > 0.0
            && let Some(pose) = root.and_then(|e| shown(&self.app.world, e))
        {
            fate_render::day_night::headlight(&mut f, pose.pos, pose.rot, r.lighting.headlight);
        }
        // Post-process effects events asked for (FATE-49): the impact frame
        // over the screen at the event's point (an explosion, a heavy hit).
        {
            let (w, h) = r.size();
            let vp = cam.view_proj(w as f32 / h.max(1) as f32);
            for (id, pos) in self.vfx.take_post() {
                let c = vp * pos.extend(1.0);
                if id == "impact-frame" && c.w > 0.0 {
                    let ndc = c.truncate() / c.w;
                    self.impact_fx
                        .trigger([ndc.x * 0.5 + 0.5, ndc.y * 0.5 + 0.5], None);
                    r.trigger_ca_spike(0.012, 0.35);
                }
            }
            let in_spark = self
                .app
                .world
                .get_resource::<fate_game::spark::SparkState>()
                .and_then(|s| s.flying.as_ref())
                .is_some();
            r.post_mut().ca.wreck_boost = if in_spark { 0.008 } else { 0.0 };
            self.impact_fx.update(self.frame_dt);
            f.impact_frame(&self.impact_fx);
        }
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
            f.see_through(own.1.contains(&e));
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
                own.1.contains(&g.frame) || g.members.iter().any(|(e, ..)| own.1.contains(e)),
            );
            let body = |e: Entity| {
                shown(&self.app.world, e).map(|t| Mat4::from_rotation_translation(t.rot, t.pos))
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
        self.draw_cranes(r, &mut f);
        {
            let _c = phase("objective_cues");
            self.cues.draw(&self.app.world, r, &mut f, f64::from(dt));
        }
        if let Some(t) = &self.terrain {
            t.draw(&mut f);
        }
        if let Some(s) = &self.showcase {
            s.draw(&mut f);
        }
        stream_vfx_geometry();
        if let Some(v) = &self.vfx_view {
            v.draw(&mut f);
            r.queue_vfx(&mut f, &v.manager);
        } else {
            r.queue_vfx(&mut f, &self.vfx);
            // Nothing on the first frame, so the first picture is not held
            // up; then the event table's effects are loaded and built a slice
            // at a time (FATE-37 playtest: the first meteor-strike took
            // 1.08 s of one frame on the web).
            self.vfx_warm = match self.vfx_warm {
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
            };
        }
        if let Some(g) = &self.game_terrain {
            g.draw(&mut f, &self.app);
        }
        {
            let _p = fate_core::prof::span("foliage draw list");
            self.foliage.draw(&mut f);
            self.grass.draw(&mut f);
            self.roadside.draw(&mut f);
            self.ambient.draw(&mut f);
        }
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
        f
    }
}

/// A span over one phase of [`Demo::frame`], for the frame profiler
/// (FATE-131): compiled away unless fate-core's `perf` feature is on.
fn phase(name: &'static str) -> fate_core::prof::Span {
    fate_core::prof::span(match name {
        "sim" => "client sim",
        "save_meta" => "client save_meta",
        "props_vfx" => "client props_vfx",
        "terrain" => "client terrain",
        "meshes" => "client meshes",
        "camera" => "client camera",
        "objective_cues" => "client objective_cues",
        _ => "client draw_list",
    })
}

/// The material for a [`Tint`] colour, made once per colour.
fn tint_material(
    r: &mut Renderer,
    cache: &mut std::collections::BTreeMap<[u8; 3], MaterialId>,
    c: [f32; 3],
) -> MaterialId {
    let key = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    *cache.entry(key).or_insert_with(|| {
        r.upload_material(&MaterialDesc {
            roughness: 0.85,
            ..MaterialDesc::solid(c)
        })
    })
}
