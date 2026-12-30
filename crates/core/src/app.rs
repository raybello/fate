//! The ECS app shell: a bevy_ecs [`World`], a fixed-tick schedule and a
//! frame schedule.

use bevy_ecs::prelude::*;
use bevy_ecs::schedule::{LogLevel, ScheduleBuildSettings, ScheduleLabel};

use crate::time::{FixedStep, Tick};
use crate::transform::{PrevTransform, Transform};

/// Label of the fixed-tick schedule (60 Hz).
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FixedMain;

/// Label of the per-frame schedule (render, audio, UI).
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct Frame;

/// First set of every tick: copies [`Transform`] into [`PrevTransform`].
/// Owned by core; game code does not add systems here.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct TickStart;

/// Reads input for the tick.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FixedPreUpdate;

/// Game rules, then physics.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FixedUpdate;

/// Damage and events.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FixedPostUpdate;

/// Frame-rate information for systems in the [`Frame`] schedule.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Default)]
pub struct FrameTime {
    /// Real time of the last frame, in seconds.
    pub frame_dt: f64,
    /// Interpolation fraction in `[0, 1)` between [`PrevTransform`] and
    /// [`Transform`]; pass it to [`crate::interp`].
    pub alpha: f32,
    /// Fixed ticks run during the last frame.
    pub ticks_this_frame: u32,
}

fn copy_prev_transforms(mut q: Query<(&Transform, &mut PrevTransform)>) {
    for (cur, mut prev) in &mut q {
        prev.0 = *cur;
    }
}

/// The app shell shared by clients, servers and the headless runner.
///
/// The [`Tick`] resource counts completed fixed ticks. Systems in the fixed
/// schedule see the tick being simulated.
pub struct App {
    /// The ECS world.
    pub world: World,
    /// Fixed-tick schedule: sets `TickStart → FixedPreUpdate → FixedUpdate →
    /// FixedPostUpdate`, in that order.
    pub fixed: Schedule,
    /// Per-frame schedule, run once per [`App::run_frame`] after the ticks.
    pub frame: Schedule,
    step: FixedStep,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// An empty app at tick 0.
    pub fn new() -> Self {
        let mut world = World::new();
        world.insert_resource(Tick(0));
        world.insert_resource(FrameTime::default());

        let mut fixed = Schedule::new(FixedMain);
        // Install functions put a group of systems in `FixedUpdate` and each
        // member in a stage that is already in it (`PreStep::Terrain`,
        // `Weapons`, ...). Bevy logs every such redundant hierarchy edge as a
        // warning at the first run, about 30 lines that hid real errors in
        // the clients' terminals (FATE-53 playtest QA, finding 13). The
        // nesting is harmless and the order is pinned by the ambiguity check
        // (`crates/game/tests/schedule_order.rs`), so the edges are not logged.
        fixed.set_build_settings(ScheduleBuildSettings {
            hierarchy_detection: LogLevel::Ignore,
            ..ScheduleBuildSettings::default()
        });
        fixed.configure_sets((TickStart, FixedPreUpdate, FixedUpdate, FixedPostUpdate).chain());
        fixed.add_systems(copy_prev_transforms.in_set(TickStart));

        Self {
            world,
            fixed,
            frame: Schedule::new(Frame),
            step: FixedStep::new(),
        }
    }

    /// Feeds real frame time: runs as many fixed ticks as the accumulator
    /// allows (at most [`crate::MAX_STEPS_PER_FRAME`]), updates
    /// [`FrameTime`], then runs the frame schedule once.
    pub fn run_frame(&mut self, frame_dt: f64) {
        let n = self.step.advance(frame_dt);
        self.step_ticks(n);
        *self.world.resource_mut::<FrameTime>() = FrameTime {
            frame_dt,
            alpha: self.step.alpha(),
            ticks_this_frame: n,
        };
        self.frame.run(&mut self.world);
    }

    /// Builds the fixed schedule and sets up its systems ahead of the first
    /// tick, which otherwise does it (FATE-65: 6 ms of a web frame). Call it
    /// once every system is added.
    pub fn prepare(&mut self) {
        // An invalid schedule is reported when it first runs.
        let _ = self.fixed.initialize(&mut self.world);
    }

    /// Runs `n` fixed ticks immediately, with no frame schedule and no real
    /// time involved. This is the headless path used by servers and
    /// `fate-sim-run`.
    pub fn step_ticks(&mut self, n: u32) {
        for _ in 0..n {
            self.fixed.run(&mut self.world);
            let mut tick = self.world.resource_mut::<Tick>();
            *tick = tick.next();
        }
    }

    /// Completed fixed ticks.
    pub fn tick(&self) -> Tick {
        *self.world.resource::<Tick>()
    }

    /// The accumulator driving [`App::run_frame`].
    pub fn fixed_step(&self) -> &FixedStep {
        &self.step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DT, Vec3, interp};

    #[derive(Component)]
    struct Velocity(Vec3);

    #[derive(Resource, Default)]
    struct Log(Vec<&'static str>);

    /// FATE-53 playtest QA, finding 13: redundant set nesting is not logged,
    /// and every other build setting keeps bevy's default.
    #[test]
    fn the_fixed_schedule_does_not_log_redundant_set_edges() {
        let app = App::new();
        let s = app.fixed.get_build_settings();
        assert_eq!(s.hierarchy_detection, LogLevel::Ignore);
        let d = ScheduleBuildSettings::default();
        assert_eq!(s.ambiguity_detection, d.ambiguity_detection);
        assert_eq!(s.auto_insert_apply_deferred, d.auto_insert_apply_deferred);
    }

    fn integrate(mut q: Query<(&mut Transform, &Velocity)>) {
        for (mut t, v) in &mut q {
            t.pos += v.0 * DT;
        }
    }

    #[test]
    fn sets_run_in_order_every_tick() {
        let mut app = App::new();
        app.world.init_resource::<Log>();
        app.fixed.add_systems((
            (|mut l: ResMut<Log>| l.0.push("post")).in_set(FixedPostUpdate),
            (|mut l: ResMut<Log>| l.0.push("update")).in_set(FixedUpdate),
            (|mut l: ResMut<Log>| l.0.push("pre")).in_set(FixedPreUpdate),
        ));
        app.step_ticks(2);
        assert_eq!(
            app.world.resource::<Log>().0,
            ["pre", "update", "post", "pre", "update", "post"]
        );
        assert_eq!(app.tick(), Tick(2));
    }

    #[test]
    fn run_frame_ticks_then_interpolates() {
        let mut app = App::new();
        app.fixed.add_systems(integrate.in_set(FixedUpdate));
        let e = app
            .world
            .spawn((
                Transform::default(),
                PrevTransform::default(),
                Velocity(Vec3::new(6.0, 0.0, 0.0)),
            ))
            .id();

        // 1.5 ticks of real time: one tick runs, alpha is 0.5.
        app.run_frame(1.5 / 60.0);
        let ft = *app.world.resource::<FrameTime>();
        assert_eq!(ft.ticks_this_frame, 1);
        assert!((ft.alpha - 0.5).abs() < 1e-4);

        let cur = *app.world.get::<Transform>(e).unwrap();
        let prev = app.world.get::<PrevTransform>(e).unwrap().0;
        assert!((cur.pos.x - 0.1).abs() < 1e-6, "6 m/s for one tick");
        assert_eq!(prev.pos.x, 0.0, "prev is the pose at the start of the tick");
        let shown = interp(&prev, &cur, ft.alpha);
        assert!((shown.pos.x - 0.05).abs() < 1e-4);
    }

    #[test]
    fn frame_schedule_runs_once_per_frame() {
        let mut app = App::new();
        app.world.init_resource::<Log>();
        app.frame
            .add_systems(|mut l: ResMut<Log>| l.0.push("frame"));
        app.run_frame(0.0);
        app.run_frame(1.0);
        assert_eq!(app.world.resource::<Log>().0.len(), 2);
        assert_eq!(app.tick(), Tick(5), "a 1 s frame is clamped to 5 ticks");
    }

    #[test]
    fn empty_run_frame_is_cheap() {
        // Budget: under 0.05 ms per frame in release. Debug builds and shared
        // CI runners are much slower, so this guard is loose; see
        // docs/architecture/core.md for the release measurement.
        let mut app = App::new();
        app.run_frame(DT_ONE_TICK);
        let n = 2_000;
        let start = std::time::Instant::now();
        for _ in 0..n {
            app.run_frame(DT_ONE_TICK);
        }
        let per_frame = start.elapsed().as_secs_f64() / f64::from(n);
        eprintln!("empty run_frame: {:.5} ms", per_frame * 1e3);
        assert!(per_frame < 1e-3, "run_frame took {:.4} ms", per_frame * 1e3);
    }

    const DT_ONE_TICK: f64 = crate::DT_F64;
}
