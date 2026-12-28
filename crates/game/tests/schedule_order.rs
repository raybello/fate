//! FATE-140: the fixed step has no ambiguous systems. Two systems that
//! share data (one writes what the other reads or writes) with no order
//! between them run in whatever order the single-threaded executor's ties
//! break, which depends on everything else installed: adding an unrelated
//! system once moved a golden. Every registered scenario is built (that
//! covers every install function and each scene's own systems) and bevy's
//! ambiguity detection must find no such pair.

use fate_core::App;

#[test]
fn the_fixed_step_has_no_ambiguous_systems() {
    let mut found = Vec::new();
    for (id, _, f) in fate_game::scenarios::registry() {
        let mut app = App::new();
        f().build(&mut app, 1);
        app.fixed.initialize(&mut app.world).unwrap();
        let names: std::collections::HashMap<_, String> = app
            .fixed
            .systems()
            .unwrap()
            .map(|(k, sys)| (k, format!("{}", sys.name())))
            .collect();
        for (a, b, shared) in app.fixed.graph().conflicting_systems().iter() {
            let shared: Vec<String> = shared
                .iter()
                .filter_map(|c| app.world.components().get_name(*c))
                .map(|n| format!("{n}"))
                .collect();
            found.push(format!(
                "{id}: {} and {} (both use {})",
                names[a],
                names[b],
                shared.join(", ")
            ));
        }
    }
    assert!(
        found.is_empty(),
        "systems that share data with no order between them; put each in its \
         fate_game::physics::PreStep or PostStep stage, and add a .before or \
         .after between two in one stage:\n{}",
        found.join("\n")
    );
}
