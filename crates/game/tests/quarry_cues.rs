//! Quarry Rush's objective cues (FATE-63 with FATE-158's cue system): the
//! local player is sent to a vein to mine, to a pile when one waits, and to
//! the refinery with a full bed.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, Tick};
use fate_game::objective_cues::{CueTargetKind, mission_targets};
use fate_game::quarry::{OreLoad, OrePile, QuarryRun};
use fate_game::scenarios::{QuarryRush, QuarryScene, Scenario};
use fate_game::vehicle::DriverInput;

#[test]
fn the_cues_follow_the_bed() {
    let mut s = QuarryRush::new(QuarryScene::Rush6);
    let mut app = App::new();
    s.build(&mut app, 1);
    assert!(
        mission_targets(&app.world).is_empty(),
        "nothing before the start"
    );
    for t in 0..125 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let kinds = |app: &App| -> Vec<CueTargetKind> {
        mission_targets(&app.world).iter().map(|t| t.kind).collect()
    };
    assert_eq!(
        kinds(&app),
        [CueTargetKind::Collect],
        "an empty bed: a vein to mine"
    );
    let refinery = app.world.resource::<QuarryRun>().layout.refinery;
    app.world.resource_mut::<QuarryRun>().piles.push(OrePile {
        pos: refinery,
        units: 50.0,
    });
    assert_eq!(
        kinds(&app),
        [CueTargetKind::Park, CueTargetKind::Collect],
        "a pile waits"
    );
    let me = app
        .world
        .query::<(Entity, &DriverInput)>()
        .iter(&app.world)
        .find(|(_, d)| d.0 == 0)
        .map(|(e, _)| e)
        .expect("slot 0");
    let bed = app.world.resource::<QuarryRun>().def.bed_units;
    app.world.get_mut::<OreLoad>(me).expect("a bed").0 = bed;
    let t = mission_targets(&app.world);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].kind, CueTargetKind::Park);
    assert!(t[0].label.starts_with("Refinery"), "{}", t[0].label);
    assert!(!t[0].inside, "the spawn rows are behind the refinery");
}
