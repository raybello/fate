//! FATE-52 Mission 2 acceptance: `test.m2.autoplay` plays "Running Water"
//! start to finish: the channel dug, six pipes hauled, both pumps held 90 s,
//! and on completion the camp has Water (so the smelter's slot appears and
//! Uncommon crafting is allowed) and the unlock flags are set. Its stages
//! are checkpointed in the save, and a save mid-mission resumes there.
//!
//! `cargo test --release -p fate-game --test m2_autoplay` (`M2_TRACE=1`
//! prints the run every 10 s).

use fate_core::{App, CurrentInputs, Tick};
use fate_game::mission::{self, MissionRun};
use fate_game::scenarios::{self, M2_AUTOPLAY_TICKS};
use fate_game::settlement::{SettlementDef, Settlements, Utility};

struct Run {
    app: App,
    scenario: Box<dyn scenarios::Scenario>,
    tick: u32,
}

impl Run {
    fn new() -> Self {
        let mut scenario = scenarios::make("test.m2.autoplay").expect("registered");
        let mut app = App::new();
        scenario.build(&mut app, 1);
        Self {
            app,
            scenario,
            tick: 0,
        }
    }
    fn step(&mut self) {
        let inputs = self.scenario.inputs(Tick(self.tick));
        self.app.world.insert_resource(CurrentInputs(inputs));
        self.app.step_ticks(1);
        if std::env::var("M2_TRACE").is_ok() && self.tick.is_multiple_of(600) {
            let r = self.app.world.resource::<MissionRun>();
            let line = r
                .objective_def()
                .map(|o| o.text.clone())
                .unwrap_or_default();
            let pos = mission::player_vehicle(&self.app.world).map(|v| {
                let f = self.app.world.resource::<fate_game::vehicle::Vehicles>().0[v]
                    .assembly
                    .root;
                use fate_sim::PhysicsWorld as _;
                self.app
                    .world
                    .resource::<fate_game::physics::Physics>()
                    .world
                    .body_state(f)
                    .pos
            });
            let origin = *self.app.world.resource::<fate_core::WorldOrigin>();
            let abs = pos.map(|p| {
                let w = origin.to_world(p);
                w.chunk.as_vec3() * fate_core::CHUNK_SIZE + w.local
            });
            let stage = self
                .app
                .world
                .get_resource::<fate_game::scenarios::M2PilotSlot>()
                .map(|s| s.0.lock().expect("pilot").stage())
                .unwrap_or_default();
            let depot = pos.map(|p| (p - r.areas["depot"].local(&origin)).length());
            let bed = mission::player_vehicle(&self.app.world).map_or(0, |v| {
                fate_game::haul::bed_count(&self.app.world, v, "cargo.pipe_section")
            });
            let inv = self
                .app
                .world
                .resource::<fate_game::items::Inventory>()
                .items
                .iter()
                .filter(|i| i.archetype == "cargo.pipe_section")
                .count();
            eprintln!(
                "t {} beat {} obj {} hauled {} bed {bed} inv {inv} depot {:?} abs {:?} {stage} | {line}",
                self.tick, r.beat, r.objective, r.hauled, depot, abs
            );
        }
        self.tick += 1;
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn mission_2_completes_and_the_camp_gets_water() {
    let mut run = Run::new();
    let mut done = None;
    let mut mid_save = None;
    while run.tick < M2_AUTOPLAY_TICKS {
        run.step();
        let r = run.app.world.resource::<MissionRun>();
        // A save from the pipes stage, for the resume check below.
        if mid_save.is_none() && r.beat == 1 && r.beat_started {
            mid_save = Some(mission::save_file(&run.app.world));
        }
        if done.is_none() && r.complete && r.cutscene.is_none() {
            done = Some(run.tick);
            break;
        }
    }
    let t = done.unwrap_or_else(|| {
        let r = run.app.world.resource::<MissionRun>();
        panic!("not complete: beat {} objective {}", r.beat, r.objective)
    });
    eprintln!("Mission 2 complete at tick {t} ({:.0} s)", t as f32 / 60.0);
    let r = run.app.world.resource::<MissionRun>();
    for flag in ["water", "smelter", "light_mounts"] {
        assert!(r.unlocks.contains(flag), "{flag}");
    }
    let camp = run.app.world.resource::<Settlements>().camp();
    assert!(camp.has(Utility::Water));
    assert!(
        SettlementDef::camp()
            .present(&camp)
            .any(|s| s.id == "smelter")
    );
    // The dug channel holds water now (FATE-137, render only).
    let chans = fate_game::channel::water_channels(&run.app.world);
    assert_eq!(chans.len(), 1);
    let t = run.app.world.resource::<fate_game::terrain::Terrain>();
    let wet = t
        .world
        .chunks()
        .filter(|(c, _)| {
            fate_world::water::channel_grid(&t.world, **c, &chans).is_some_and(|g| g.any())
        })
        .count();
    eprintln!("channel water in {wet} chunks");
    assert!(wet >= 3, "channel water in {wet} chunks");
    // The save carries it.
    let save = mission::save_file(&run.app.world);
    assert!(save.missions["m2_running_water"].complete);
    assert!(Settlements(save.settlements).camp().has(Utility::Water));

    // A save from the pipes stage resumes there in a fresh session.
    let mid = mid_save.expect("a save at the pipes stage");
    let mut back = Run::new();
    // No water before the camp has it.
    assert!(fate_game::channel::water_channels(&back.app.world).is_empty());
    assert!(mission::resume(&mut back.app, &mid));
    let r = back.app.world.resource::<MissionRun>();
    assert_eq!(r.beat, 1, "resumed at the pipes stage");
    assert!(!r.complete);
}
