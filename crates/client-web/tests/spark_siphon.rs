//! The siphon that marks a player escaping a wreck as a spark ends with the
//! spark (FATE-62): the sim's own events, through the client's effects.
#![cfg(feature = "render")]

use bevy_ecs::entity::Entity;
use bevy_ecs::message::Messages;
use fate_core::vfx::{VfxEvent, VfxKind};
use fate_core::{App, CurrentInputs, InputFrame, Quat, Vec3};
use fate_game::possess::{self, BUTTON_POSSESS};
use fate_game::scavenge::BUTTON_INTERACT;
use fate_game::spark::{self, SparkEnd, SparkState};
use fate_game::vehicle::{self, DriverInput, PartHealth, Vehicles};
use fate_game::{damage, garage, physics};
use fate_render::vfx::VfxManager;
use fate_sim::Isometry;
use fate_sim::vehicle::{PartKind, Surface};

/// A pickup on flat ground, and a pump 20 m away that a spark can possess.
fn scene() -> (App, Entity) {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    damage::install(&mut app);
    let _ = fate_game::scenarios::fixed_box(
        &mut app,
        Vec3::new(100.0, 0.5, 100.0),
        Vec3::new(0.0, -0.5, 0.0),
        Quat::IDENTITY,
        Surface::Asphalt,
    );
    let def = fate_game::content::vehicle("vehicle.pickup_4x4_art").unwrap();
    let at = Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0));
    let e = vehicle::spawn_vehicle(&mut app, &def, garage::library(), at).unwrap();
    app.world.entity_mut(e).insert(DriverInput(0));
    possess::install(&mut app, e);
    possess::spawn_machine_stub(&mut app, Vec3::new(20.0, 0.0, 0.0), false);
    app.world.init_resource::<CurrentInputs>();
    app.step_ticks(30);
    (app, e)
}

/// Destroys the frame, which wrecks the vehicle.
fn wreck(app: &mut App, e: Entity) {
    let v = app.world.resource::<Vehicles>();
    let v = v.0.iter().find(|v| v.entity == e).unwrap();
    let frame = v
        .assembly
        .parts
        .iter()
        .position(|p| p.kind == PartKind::Frame)
        .unwrap();
    let frame = v.parts[frame];
    app.world.get_mut::<PartHealth>(frame).unwrap().current = 0.0;
}

/// Steps `ticks` and shows the siphons (and what stops them) as the client does.
fn play(app: &mut App, fx: &mut VfxManager, ticks: u32, buttons: u32) {
    for _ in 0..ticks {
        let f = InputFrame {
            buttons,
            ..Default::default()
        };
        app.world.insert_resource(CurrentInputs(vec![f]));
        app.step_ticks(1);
        let events: Vec<VfxEvent> = app
            .world
            .resource_mut::<Messages<VfxEvent>>()
            .drain()
            .collect();
        for ev in events {
            if matches!(ev.kind, VfxKind::PossessSiphon | VfxKind::Stop) {
                fx.handle_event(&ev);
            }
        }
        fx.update(1.0 / 60.0);
    }
}

#[test]
fn every_siphon_is_gone_a_second_after_its_stop() {
    // How the spark ends: timed out, given up, a possession, replaced by the
    // player's next vehicle.
    for (how, ticks, buttons) in [
        ("timed out", 16 * 60, 0),
        ("gave up", 2, BUTTON_INTERACT),
        ("possessed", 65, BUTTON_POSSESS),
        ("replaced", 0, 0),
    ] {
        let (mut app, e) = scene();
        let mut fx = VfxManager::new();
        wreck(&mut app, e);
        play(&mut app, &mut fx, 30, 0);
        assert!(app.world.resource::<SparkState>().flying.is_some());
        assert_eq!(fx.live(), 1, "{how}: a siphon while the spark flies");
        if how == "replaced" {
            spark::end(&mut app.world, 0, SparkEnd::Replaced);
        }
        play(&mut app, &mut fx, ticks, buttons);
        assert!(app.world.resource::<SparkState>().flying.is_none(), "{how}");
        play(&mut app, &mut fx, 60, 0);
        assert_eq!(fx.live(), 0, "{how}: siphons left a second after the Stop");
    }
}
