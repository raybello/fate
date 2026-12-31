//! FATE-158: the objective cues' targets, read from the running mission.
//! Mission 1 resumed at the crane beat rings the loading bay (a parking
//! spot) and confirms once the pickup is in it; Mission 2's dig gives the
//! channel as a path from start to finish with nothing dug, starting at
//! its first sample. The targets are read from `&World` only.

use fate_core::App;
use fate_game::mission::{self, MissionRun};
use fate_game::objective_cues::{CueTargetKind, hint_line, mission_targets};
use fate_game::scenarios;

fn resumed(scene: &str, beat_id: &str, area: &str) -> App {
    let mut app = App::new();
    let mut s = scenarios::make(scene).expect("registered");
    s.build(&mut app, 1);
    let mut save = mission::save_file(&app.world);
    let run = app.world.resource::<MissionRun>().clone();
    let beat = run
        .def
        .beats
        .iter()
        .position(|b| b.id == beat_id)
        .expect("the beat");
    save.missions.insert(
        run.def.id.clone(),
        fate_game::save::MissionSave {
            checkpoint_beat: beat as u32,
            checkpoint_area: area.into(),
            loadout: Vec::new(),
            complete: false,
            project: Default::default(),
        },
    );
    assert!(mission::resume(&mut app, &save));
    // The beat starts and its cutscene (if any) is skipped by the runner's
    // own clock: step until an objective is in hand.
    for _ in 0..1200 {
        app.step_ticks(1);
        let r = app.world.resource::<MissionRun>();
        if r.beat_started && r.cutscene.is_none() {
            break;
        }
    }
    app
}

#[test]
fn the_loading_bay_is_a_park_ring() {
    let app = resumed("m1.first_host", "possess", "site");
    let t = mission_targets(&app.world);
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!(t[0].kind, CueTargetKind::Park);
    assert_eq!(t[0].label, "Loading bay");
    assert!(t[0].radius > 0.0 && !t[0].inside);
    // The objective has a hint of its own; the cue's is there for those
    // without one.
    assert_eq!(hint_line(&t), Some("Park inside the ring"));
}

#[test]
fn the_dig_is_a_path_from_its_first_sample() {
    let mut app = resumed("m2.running_water", "dig", "camp_pad");
    // Skip the possession: the dig objective in hand.
    {
        let mut r = app.world.resource_mut::<MissionRun>();
        r.objective = 1;
    }
    let t = mission_targets(&app.world);
    let dig = t
        .iter()
        .find(|x| x.kind == CueTargetKind::Dig)
        .expect("a dig target");
    let p = dig.path.as_ref().expect("a path");
    let run = app.world.resource::<MissionRun>();
    assert_eq!(p.points.len(), run.channels["water_channel"].samples.len());
    assert!(p.points.len() > 10);
    assert!(p.done.iter().all(|d| !d), "nothing dug yet");
    assert_eq!(p.next(), Some(0));
    assert!(
        dig.pos.distance(p.points[0]) < 1e-4,
        "start at the first sample"
    );
}

/// In a match (FATE-60) every other vehicle is an `Opponent` target where
/// it stands, with the kind's hint; the player's own is not.
#[test]
fn a_match_marks_the_other_vehicles() {
    use fate_game::objective_cues::match_targets;
    let mut app = App::new();
    scenarios::make("test.lagcomp.strafe")
        .expect("registered")
        .build(&mut app, 1);
    let vs = app.world.resource::<fate_game::vehicle::Vehicles>();
    let (own, other) = (vs.0[0].entity, vs.0[1].assembly.root);
    let at = {
        use fate_sim::PhysicsWorld as _;
        app.world
            .resource::<fate_game::physics::Physics>()
            .world
            .body_state(other)
            .pos
    };
    let t = match_targets(&app.world, own);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].kind, CueTargetKind::Opponent);
    assert!((t[0].pos - at).length() < 1e-4);
    assert_eq!(
        hint_line(&t),
        Some("Wreck the other vehicle before time runs out")
    );
}

/// Online in Scrapyard Brawl (FATE-62) a player sees the hold zone and the
/// other team's vehicles, not their own team's, and not a wreck's. Before the
/// match runs there is nothing to show.
#[test]
fn a_brawl_marks_the_zone_and_the_enemies() {
    use fate_game::activity::MatchClock;
    use fate_game::brawl::match_targets;
    use fate_game::vehicle::{DriverInput, Vehicles};
    let mut app = App::new();
    scenarios::make("test.brawl.bots12")
        .expect("registered")
        .build(&mut app, 1);
    let slot_of = |app: &App, slot: usize| {
        let vs = app.world.resource::<Vehicles>();
        let mut v = vs.0.iter().map(|v| v.entity);
        v.find(|e| {
            app.world
                .get::<DriverInput>(*e)
                .is_some_and(|d| d.0 == slot)
        })
        .expect("a vehicle")
    };
    // Slot 7 is in team 1.
    let own = slot_of(&app, 7);
    assert!(match_targets(&app.world, own).is_empty());
    *app.world.resource_mut::<MatchClock>() = MatchClock {
        running_from: Some(0),
        players: 12,
        ..Default::default()
    };
    let t = match_targets(&app.world, own);
    assert_eq!(t[0].kind, CueTargetKind::Defend);
    let enemies = |t: &[fate_game::objective_cues::CueTarget]| {
        t.iter().filter(|t| t.kind == CueTargetKind::Enemy).count()
    };
    assert_eq!((t.len(), enemies(&t)), (7, 6));
    assert_eq!(hint_line(&t), None);
    let first = slot_of(&app, 0);
    app.world
        .entity_mut(first)
        .insert(fate_game::damage::Wrecked {
            cause: fate_game::damage::WreckCause::Frame,
            tick: 0,
            respawned: false,
        });
    assert_eq!(enemies(&match_targets(&app.world, own)), 5);
}

/// Online the hold zone's cue follows the slot the server gave the player
/// (`LocalSlot`), and the first player's offline.
#[test]
fn the_brawl_zone_confirms_for_the_players_own_slot() {
    use fate_game::activity::{LocalSlot, MatchClock};
    use fate_sim::PhysicsWorld as _;
    let mut app = App::new();
    scenarios::make("test.brawl.bots12")
        .expect("registered")
        .build(&mut app, 1);
    app.world.resource_mut::<MatchClock>().running_from = Some(0);
    let slot3 = {
        let world = &app.world;
        let vs = world.resource::<fate_game::vehicle::Vehicles>();
        vs.0.iter()
            .find(|v| {
                world
                    .get::<fate_game::vehicle::DriverInput>(v.entity)
                    .is_some_and(|d| d.0 == 3)
            })
            .expect("slot 3's vehicle")
            .assembly
            .root
    };
    let zone = fate_game::objective_cues::targets(&app.world);
    assert_eq!(zone.len(), 1, "{zone:?}");
    assert_eq!(zone[0].kind, CueTargetKind::Defend);
    let mut physics = app.world.resource_mut::<fate_game::physics::Physics>();
    let mut at = physics.world.body_state(slot3);
    at.pos = zone[0].pos;
    physics.world.set_body_state(slot3, &at);
    let inside = |app: &App| fate_game::objective_cues::targets(&app.world)[0].inside;
    assert!(!inside(&app), "the first player is not in it");
    app.world.insert_resource(LocalSlot(3));
    assert!(inside(&app), "slot 3 is");
}
