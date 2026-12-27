//! Mission 1 rules that need no full playthrough (FATE-37): the intro can
//! be skipped, the vehicle is held while it plays, Possession is gated until
//! the mission teaches it, and a flipped vehicle respawns at the last
//! checkpoint.

use fate_core::{App, CurrentInputs, InputFrame, Quat, Tick, Vec3};
use fate_game::mission::{MissionEvent, MissionEvents, MissionRun};
use fate_game::physics::Physics;
use fate_game::possess::BUTTON_POSSESS;
use fate_game::scavenge::BUTTON_INTERACT;
use fate_game::scenarios::{self};
use fate_game::vehicle::Vehicles;
use fate_sim::PhysicsWorld;

fn scene() -> App {
    let mut s = scenarios::make("m1.first_host").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    app.world.resource_mut::<MissionEvents>().keep = true;
    app
}

fn step(app: &mut App, f: InputFrame) {
    app.world.insert_resource(CurrentInputs(vec![f]));
    app.step_ticks(1);
}

fn frame_pos(app: &App) -> (Vec3, Quat) {
    let root = app.world.resource::<Vehicles>().0[0].assembly.root;
    let s = app.world.resource::<Physics>().world.body_state(root);
    (s.pos, s.rot)
}

#[test]
fn the_intro_skips_holds_the_truck_and_a_flip_respawns() {
    let mut app = scene();
    let start = frame_pos(&app).0;
    // Full throttle during the cutscene: the truck is held.
    for _ in 0..60 {
        step(
            &mut app,
            InputFrame {
                throttle: 127,
                ..Default::default()
            },
        );
    }
    assert!(app.world.resource::<MissionRun>().cutscene.is_some());
    // Along the ground: the truck settles onto its tyre springs as it lands
    // (FATE-113), but must not drive off.
    let d = frame_pos(&app).0 - start;
    let moved = Vec3::new(d.x, 0.0, d.z).length();
    assert!(moved < 0.3, "the truck moved {moved} m during the cutscene");
    // Hold Interact for the skip (0.6 s).
    for _ in 0..40 {
        step(
            &mut app,
            InputFrame {
                buttons: BUTTON_INTERACT,
                ..Default::default()
            },
        );
    }
    let run = app.world.resource::<MissionRun>();
    assert!(
        run.cutscene.is_none(),
        "still playing at tick {}",
        app.tick().0
    );
    assert_eq!(run.beat_def().map(|b| b.id.as_str()), Some("wake"));
    let ev = &app.world.resource::<MissionEvents>().events;
    assert!(ev.contains(&MissionEvent::CutsceneEnded {
        id: "m1_intro".into(),
        skipped: true
    }));

    // Possession is not taught yet: holding Possess does nothing.
    for _ in 0..10 {
        step(
            &mut app,
            InputFrame {
                buttons: BUTTON_POSSESS,
                ..Default::default()
            },
        );
    }
    let i = app.world.resource::<CurrentInputs>().0[0];
    assert_eq!(i.buttons & BUTTON_POSSESS, 0);

    // Turn the truck onto its roof, end over end: after 4 s it respawns at
    // the spawn checkpoint, upright. (Rolled about its long axis, it could
    // land on a slope of the voxel ground and roll back onto its wheels.)
    {
        let (c, _) = frame_pos(&app);
        let flip = Quat::from_rotation_x(core::f32::consts::PI);
        let bodies: Vec<_> = app.world.resource::<Vehicles>().0[0]
            .assembly
            .parts
            .iter()
            .map(|p| p.body)
            .collect();
        let mut p = app.world.resource_mut::<Physics>();
        for b in bodies {
            let mut s = p.world.body_state(b);
            s.pos = c + Vec3::new(0.0, 1.5, 0.0) + flip * (s.pos - c);
            s.rot = flip * s.rot;
            s.lin_vel = Vec3::ZERO;
            s.ang_vel = Vec3::ZERO;
            p.world.set_body_state(b, &s);
        }
    }
    let mut respawned = None;
    for t in 0..400 {
        step(&mut app, InputFrame::default());
        if app
            .world
            .resource::<MissionEvents>()
            .events
            .contains(&MissionEvent::Respawned)
        {
            respawned = Some(t);
            break;
        }
    }
    let t = respawned.expect("no respawn after a flip");
    // 4 s once it reads as flipped: 240 ticks, the first at t = 0. It reads
    // as flipped from the turn, so that is the soonest.
    assert!((239..480).contains(&t), "respawned after {t} ticks");
    for _ in 0..60 {
        step(&mut app, InputFrame::default());
    }
    let (pos, rot) = frame_pos(&app);
    assert!((rot * Vec3::Y).y > 0.9, "not upright");
    assert!(
        (pos - start).length() < 2.0,
        "respawned at {pos:?}, spawn {start:?}"
    );
    assert_eq!(app.world.resource::<MissionRun>().respawns, 1);
    let _ = Tick(0);
}
