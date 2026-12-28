//! FATE-37 (the stacked pickups at spawn on the hosted playtest): Mission 1
//! holds exactly one player vehicle, drawn as one vehicle, after the scene is
//! built, after five reload-and-resume cycles, and after loading a save an
//! older build wrote.

use fate_core::App;
use fate_game::save::SaveFile;
use fate_game::vehicle::{Vehicle, Vehicles};
use fate_game::{mission, scenarios};

fn built() -> App {
    let mut app = App::new();
    scenarios::make("m1.first_host")
        .expect("registered")
        .build(&mut app, 1);
    app
}

/// Panics unless the scene has one vehicle, the pickup, every part of it
/// drawn from the pickup's model against its own pose.
fn one_pickup(app: &mut App, when: &str) {
    let live = app.world.query::<&Vehicle>().iter(&app.world).count();
    let vs = &app.world.resource::<Vehicles>().0;
    assert_eq!((live, vs.len()), (1, 1), "{when}: vehicles");
    let model = fate_game::content::vehicle(&vs[0].assembly.id)
        .expect("vehicle file")
        .model;
    for p in &vs[0].assembly.parts {
        if let Some((path, _)) = &p.visual
            && model.as_deref() == Some(path.as_str())
        {
            assert_eq!(
                p.visual_frame, p.pose_vs,
                "{when}: {}{} would draw the whole pickup",
                p.part_id, p.suffix
            );
        }
    }
}

#[test]
fn one_pickup_after_spawn_and_five_reloads() {
    let mut app = built();
    app.step_ticks(10);
    one_pickup(&mut app, "spawn");
    let mut save = mission::save_file(&app.world);
    for cycle in 1..=5 {
        let mut app = built();
        assert!(mission::resume(&mut app, &save), "cycle {cycle}: resumes");
        app.step_ticks(10);
        one_pickup(&mut app, &format!("reload {cycle}"));
        save = mission::save_file(&app.world);
    }
}

#[test]
fn one_pickup_from_a_save_an_older_build_wrote() {
    let save = SaveFile::from_text(include_str!("data/save_fate37.ron")).expect("old save loads");
    let mut app = built();
    assert!(mission::resume(&mut app, &save));
    app.step_ticks(10);
    one_pickup(&mut app, "old save");
}
