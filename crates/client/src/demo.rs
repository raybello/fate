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
#[path = "decal_view.rs"]
pub mod decal_view;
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
#[path = "demo_frame.rs"]
mod demo_frame;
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
#[path = "impostor_view.rs"]
pub mod impostor_view;
#[path = "look_view.rs"]
pub mod look_view;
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
#[path = "trail_view.rs"]
pub mod trail_view;
#[path = "vfx_view.rs"]
pub mod vfx_view;
#[path = "weather_view.rs"]
pub mod weather_view;
#[path = "workbench_view.rs"]
pub mod workbench_view;

use demo_aim::*;
pub use demo_budget::*;
pub use demo_camera::*;
pub use demo_cinema::*;
use demo_draw::*;
use demo_frame::*;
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
    /// The orbit view keeps its own target instead of the focus body's place
    /// (a map seen from above, for captures).
    pub orbit_free: bool,
    /// The share of the orbit rig's boom shown (FATE-158): cut in at once
    /// when the world or the ground comes in, let back out smoothly.
    orbit_boom: Option<f32>,
    /// How far the own vehicle is faded round the reticle and round the
    /// locked target, 0..1 (FATE-158, eased).
    see_through: [f32; 2],
    /// The body the camera follows (the native captures repoint it).
    pub focus: Option<Entity>,
    /// Draw tread meshes (FATE-135); off, they are left out as before the
    /// tread nodes were drawn (for the tread capture's cost comparison).
    pub draw_treads: bool,
    scenario: String,
    /// The day and night clock, if the hour runs (the native client keeps
    /// it across a scene reload).
    pub lighting_clock: Option<fate_render::day_night::Clock>,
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
    /// Dust and mud behind the wheels (FATE-128 motion), the client's alone.
    pub trails: trail_view::TrailView,
    /// The open world's weather (FATE-160): dust storms, rain and wet
    /// ground, the client's alone.
    pub weather: weather_view::WeatherView,
    /// The match's clock for the weather, s, online (the server's).
    pub(crate) weather_clock: Option<f64>,
    /// The open world's ground decals (FATE-161): road paint, cracks,
    /// potholes, oil, skid marks and scorch.
    pub decals: decal_view::DecalView,
    /// The open world's look (FATE-128): grade, sky and fog by biome and
    /// time of day.
    pub look: look_view::LookView,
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
        self.frame_sim(r, dt);
        self.frame_save_meta(dt);
        self.frame_props_vfx(r, dt);
        self.frame_terrain(r, dt);
        self.frame_meshes(r, dt);
        let view = self.frame_camera(r, dt);
        let _p = phase("draw_list");
        let mut f = r.begin_frame(&view.cam);
        f.see_through_circles(view.cuts);
        if let Some(probes) = &mut self.irradiance
            && let Some(physics) = self.app.world.get_resource::<fate_game::physics::Physics>()
        {
            use fate_sim::PhysicsWorld as _;
            let focus = view.cam.eye;
            let filter = fate_sim::QueryFilter {
                groups: fate_sim::CollisionGroups::new(
                    fate_sim::groups::ALL,
                    fate_sim::groups::TERRAIN,
                ),
                ..Default::default()
            };
            probes.shade(&mut f, focus, view.origin, |pos, dir, length| {
                physics
                    .world
                    .raycast(pos, dir, length, filter)
                    .map(|hit| hit.toi)
            });
        }
        if r.lighting.headlight > 0.0
            && let Some(pose) = view
                .root
                .and_then(|e| shown(&self.app.world, e, view.alpha))
        {
            fate_render::day_night::headlight(&mut f, pose.pos, pose.rot, r.lighting.headlight);
        }
        // Post-process effects events asked for (FATE-49): the impact frame
        // over the screen at the event's point (an explosion, a heavy hit).
        {
            let (w, h) = r.size();
            let vp = view.cam.view_proj(w as f32 / h.max(1) as f32);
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
        self.draw_bodies(&mut f, &view.own.1, view.alpha);
        self.draw_groups(r, &mut f, &view.own.1, view.alpha);
        self.draw_cranes(r, &mut f);
        {
            let _c = phase("objective_cues");
            self.cues
                .draw(&self.app.world, r, &mut f, f64::from(self.frame_dt));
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
            self.vfx_warm = self.warm_vfx(r);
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
            self.decals.draw(&mut f);
        }
        self.draw_overlay(r, &mut f, view.tick, status);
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
