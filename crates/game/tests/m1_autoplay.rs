//! `test.m1.autoplay` (FATE-37 acceptance): Mission 1 plays start to finish
//! from scripted (closed-loop) inputs, every beat completes in order, the
//! unlock flags persist through a save, and a save made at a checkpoint
//! resumes the mission there with the player's fitted tyres.
//!
//! The full mission is about 11,000 ticks of the 25-body pickup on streamed
//! terrain, so these tests run in release builds only (the CI golden job
//! runs them; `cargo test --release -p fate-game --test m1_autoplay`). Debug
//! builds skip them.

use fate_core::{App, CurrentInputs, Tick, Vec3};
use fate_game::mission::{self, MissionEvent, MissionEvents, MissionRun};
use fate_game::save::{MemoryStore, SLOT0, SaveStore};
use fate_game::scenarios::{self, AUTOPLAY_TICKS, Scenario};
use fate_game::vehicle::Vehicles;
use fate_sim::PhysicsWorld as _;

const BEATS: [&str; 10] = [
    "spark_fall",
    "wake",
    "find_tires",
    "craft_tires",
    "fit_tires",
    "the_road",
    "crystal_seed",
    "possess",
    "deliver",
    "camp",
];

struct Run {
    app: App,
    scenario: Box<dyn Scenario>,
    tick: u32,
    events: Vec<(u32, MissionEvent)>,
}

impl Run {
    fn new(seed: u64) -> Self {
        let mut scenario = scenarios::make("test.m1.autoplay").expect("registered");
        let mut app = App::new();
        scenario.build(&mut app, seed);
        app.world.resource_mut::<MissionEvents>().keep = true;
        Self {
            app,
            scenario,
            tick: 0,
            events: Vec::new(),
        }
    }

    fn step(&mut self) {
        let inputs = self.scenario.inputs(Tick(self.tick));
        self.app.world.insert_resource(CurrentInputs(inputs));
        self.app.step_ticks(1);
        let mut ev = self.app.world.resource_mut::<MissionEvents>();
        for e in ev.events.drain(..) {
            if std::env::var("M1_TRACE").is_ok() {
                eprintln!("ev {} {e:?}", self.tick);
            }
            self.events.push((self.tick, e));
        }
        self.tick += 1;
    }

    /// With `M1_TRACE`: the crane's angles, its magnet face, the crate and
    /// the bed (FATE-125).
    fn trace_crane(&self) {
        let w = &self.app.world;
        let Some(rig) = fate_game::crane::rigs(w).first().copied() else {
            return;
        };
        let r = w.resource::<MissionRun>();
        let crate_pos = r.tags.get("crate").and_then(|t| t.body).and_then(|b| {
            let p = &w.resource::<fate_game::physics::Physics>().world;
            p.body_exists(b).then(|| p.body_state(b).pos)
        });
        let held = w
            .get_resource::<fate_game::crane::Magnets>()
            .is_some_and(|m| m.held.contains_key(&rig.entity));
        eprintln!(
            "crane {:>5} angles {:?} face {:?} crate {:?} bed {:?} held {held} obj {:?}",
            self.tick,
            fate_game::crane::angles(w, &rig),
            fate_game::crane::magnet_face(w, &rig).0,
            crate_pos,
            mission::bed_centre(w),
            r.objective_def().map(|o| o.text.as_str()),
        );
    }

    /// Steps until `done` or `limit` ticks. With `M1_TRACE` set, prints
    /// where the player is every 10 s.
    fn run_until(&mut self, limit: u32, done: impl Fn(&MissionRun) -> bool) -> bool {
        while self.tick < limit {
            self.step();
            if self.tick.is_multiple_of(600) && std::env::var("M1_TRACE").is_ok() {
                let r = self.app.world.resource::<MissionRun>();
                let pos = mission::player_vehicle(&self.app.world).map(|v| {
                    let root = self.app.world.resource::<Vehicles>().0[v].assembly.root;
                    self.app
                        .world
                        .resource::<fate_game::physics::Physics>()
                        .world
                        .body_state(root)
                        .pos
                });
                if let Some(v) = mission::player_vehicle(&self.app.world) {
                    let e = &self.app.world.resource::<Vehicles>().0[v];
                    let t = &e.drive_telemetry;
                    eprintln!(
                        "      gear {} rpm {:.0} heat {:.2} limp {}",
                        t.gear, t.rpm, t.heat, t.limp
                    );
                }
                {
                    let p = self.app.world.resource::<fate_game::possess::Possession>();
                    eprintln!(
                        "      host {:?} home {:?} target {:?} hold {} needs_release {} action {:?}",
                        p.host, p.home, p.target, p.hold_ticks, p.needs_release, r.action
                    );
                }
                eprintln!(
                    "tick {:>5}  {:<14} {:?}  at {:?}",
                    self.tick,
                    r.beat_def().map_or("-", |b| b.id.as_str()),
                    r.objective_def().map(|o| o.text.as_str()),
                    pos.unwrap_or(Vec3::ZERO)
                );
            }
            if self.tick.is_multiple_of(60) && std::env::var("M1_TRACE").is_ok() {
                self.trace_crane();
            }
            if done(self.app.world.resource::<MissionRun>()) {
                return true;
            }
        }
        false
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only: about 11,000 ticks")]
fn mission_1_plays_start_to_finish() {
    let mut r = Run::new(1);
    let done = r.run_until(AUTOPLAY_TICKS, |m| m.complete);
    let run = r.app.world.resource::<MissionRun>().clone();
    for (t, b) in &run.log {
        eprintln!(
            "beat {b:<14} ended at tick {t:>5} ({:.1} s)",
            *t as f32 / 60.0
        );
    }
    assert!(
        done,
        "the mission did not complete in {AUTOPLAY_TICKS} ticks"
    );
    let ended: Vec<&str> = run.log.iter().map(|(_, b)| b.as_str()).collect();
    assert_eq!(ended, BEATS);
    assert_eq!(run.respawns, 0, "the autopilot wrecked the pickup");
    // Every action worked the first time.
    for (_, e) in &r.events {
        if let MissionEvent::Action { verb, error } = e {
            assert_eq!(error, &None, "{verb}");
        }
    }
    // The two cutscenes played to the end (the autopilot never skips).
    let ended: Vec<(String, bool)> = r
        .events
        .iter()
        .filter_map(|(_, e)| match e {
            MissionEvent::CutsceneEnded { id, skipped } => Some((id.clone(), *skipped)),
            _ => None,
        })
        .collect();
    assert_eq!(
        ended,
        [
            ("m1_intro".to_string(), false),
            ("m1_seed".to_string(), false)
        ]
    );
    // The unlock flags persist through the save store.
    let mut store = MemoryStore::default();
    store
        .store(SLOT0, &mission::save_file(&r.app.world))
        .expect("save");
    let back = store.load(SLOT0).expect("load").expect("saved");
    for f in ["camp", "workbench", "possession", "m1_complete"] {
        assert!(back.unlocks.contains(f), "{f} not saved");
    }
    assert!(back.missions["m1_first_host"].complete);
    // The pickup became the first garage vehicle, with its fitted tyres,
    // and the garage rides in the save (FATE-98).
    assert_eq!(back.garage.vehicles.len(), 1, "story pickup granted");
    let v = &back.garage.vehicles[0];
    assert_eq!(v.loadout.vehicle, "vehicle.pickup_4x4_art");
    assert!(
        v.loadout
            .fitted
            .iter()
            .any(|(a, i)| a.starts_with("ANCHOR_wheel") && i.archetype == "tire.all_terrain"),
        "{:?}",
        v.loadout.fitted.keys().collect::<Vec<_>>()
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only: about 12,000 ticks")]
fn a_checkpoint_save_resumes_at_the_site_with_the_fitted_tyres() {
    // Play to the Possession checkpoint at the settlement site and save there.
    let mut r = Run::new(1);
    let reached = r.run_until(AUTOPLAY_TICKS, |m| {
        m.checkpoint
            .as_ref()
            .is_some_and(|(b, _)| BEATS[*b] == "possess")
    });
    assert!(reached, "never reached the possession checkpoint");
    let mut store = MemoryStore::default();
    store
        .store(SLOT0, &mission::save_file(&r.app.world))
        .expect("save");
    let saved = store.load(SLOT0).expect("load").expect("saved");
    let m = &saved.missions["m1_first_host"];
    assert_eq!((m.checkpoint_beat, m.checkpoint_area.as_str()), (7, "site"));
    assert!(
        m.loadout
            .iter()
            .filter(|(a, p)| a.starts_with("ANCHOR_wheel") && p == "tire.all_terrain")
            .count()
            == 4,
        "{:?}",
        m.loadout
    );

    // A fresh scene resumes there: the pickup on all-terrain tyres at the
    // site, the forklift and crate waiting, and the mission completes.
    let mut back = Run::new(1);
    assert!(mission::resume(&mut back.app, &saved));
    let ok = back.run_until(6000, |m| m.complete);
    let run = back.app.world.resource::<MissionRun>().clone();
    let ended: Vec<&str> = run.log.iter().map(|(_, b)| b.as_str()).collect();
    assert!(ok, "resumed mission did not complete: {ended:?}");
    assert_eq!(ended, ["possess", "deliver", "camp"]);
    let v = mission::player_vehicle(&back.app.world).expect("player");
    let parts: Vec<String> = back.app.world.resource::<Vehicles>().0[v]
        .assembly
        .parts
        .iter()
        .map(|p| p.part_id.clone())
        .collect();
    assert_eq!(
        parts.iter().filter(|p| *p == "tire.all_terrain").count(),
        4,
        "{parts:?}"
    );
    assert_eq!(
        back.app
            .world
            .resource::<fate_game::items::Inventory>()
            .materials,
        saved.inventory.materials
    );
}
