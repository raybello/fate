//! FATE-52 camp foundation: the camp's utilities survive the save, and the
//! solo map is the player's world, whose terrain edits persist through the
//! world store (FATE-47) while a terrain with no store keeps exact edits.
//!
//! `cargo test --release -p fate-game --test settlement`.

use fate_core::math::I64Vec3;
use fate_core::{App, Vec3, WorldPos};
use fate_game::physics;
use fate_game::save::SaveFile;
use fate_game::settlement::{SettlementDef, Settlements, Utility};
use fate_game::terrain::{self, Terrain};
use fate_sim::PhysicsWorld as _;
use fate_world::persist::{MemoryWorldStore, WorldKind, WorldStore};
use fate_world::source::LayeredFlatSource;
use fate_world::{ChunkCoord, Edit, EditOp, Material, WorldData};

const GROUND: f32 = 4.25;

fn app() -> App {
    let mut app = App::new();
    physics::install(&mut app);
    let world = WorldData::new(
        7,
        Box::new(LayeredFlatSource {
            height: GROUND,
            top: Material::Dirt,
            top_depth: 0.5,
            below: Material::Rock,
        }),
    );
    terrain::install(&mut app, Terrain::new(world));
    for x in -1..=1 {
        for z in -1..=1 {
            app.world
                .resource_mut::<Terrain>()
                .world
                .load(ChunkCoord::new(x, 0, z));
        }
    }
    app
}

fn dig(app: &mut App, x: f32, z: f32) {
    let e = Edit::sphere(
        WorldPos::new(I64Vec3::ZERO, Vec3::new(x, GROUND, z)),
        1.3,
        EditOp::Remove,
        Material::Air,
    );
    app.world.resource_mut::<Terrain>().world.apply(&e);
}

fn hash(app: &App) -> u64 {
    app.world.resource::<Terrain>().world.hash()
}

#[test]
fn the_camps_utilities_survive_the_save() {
    let mut st = Settlements::default();
    assert!(!st.camp().has(Utility::Water));
    st.grant_camp(Utility::Water);
    let mut save = SaveFile::new(Default::default());
    save.settlements = st.0.clone();
    let back = SaveFile::from_text(&save.to_text().expect("text")).expect("read");
    let camp = Settlements(back.settlements).camp();
    assert!(camp.has(Utility::Water));
    let access = SettlementDef::camp().crafting(&camp);
    assert!(
        access
            .stations
            .contains(&fate_game::craft::Station::Smelter)
    );
    // A save from before FATE-52 loads with no settlements and no world.
    let old = "(version: 1, inventory: (items: [], materials: {}))";
    if let Ok(f) = SaveFile::from_text(old) {
        assert!(f.settlements.is_empty() && f.world.is_none());
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_player_world_keeps_its_edits_across_a_restart() {
    let mut store = MemoryWorldStore::default();
    let mut live = app();
    let id = terrain::attach_world_store(&mut live, &mut store, None).expect("attach");
    assert_eq!(
        store.world(&id).expect("read").expect("exists").kind,
        WorldKind::PlayerWorld
    );
    for i in 0..40 {
        dig(&mut live, 2.0 + i as f32 * 0.7, 3.0 + (i % 5) as f32 * 1.1);
    }
    terrain::save_world_now(&mut live, &mut store).expect("save");
    let before = hash(&live);
    // A fresh session reopens the world the save names.
    let mut back = app();
    let again = terrain::attach_world_store(&mut back, &mut store, Some(&id)).expect("reopen");
    assert_eq!(again, id);
    assert_eq!(hash(&back), before, "the reopened world differs");
    // Without a store the terrain keeps exact edits and saves nothing.
    let mut plain = app();
    dig(&mut plain, 2.33333, 3.0);
    let e = plain.world.resource::<Terrain>().world.edits[0];
    assert_eq!(e.pos.local.x, 2.33333);
    assert!(plain.world.resource::<Terrain>().world.saved.is_none());
}

/// The solo save carries the garage (FATE-98) beside the camp's utilities
/// and the player's world id (FATE-52).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_save_carries_the_garage_beside_settlements_and_the_world() {
    let mut store = MemoryWorldStore::default();
    let mut live = app();
    let id = terrain::attach_world_store(&mut live, &mut store, None).expect("attach");
    live.world.insert_resource(fate_game::garage::Garage {
        next_id: 7,
        ..Default::default()
    });
    let mut st = Settlements::default();
    st.grant_camp(Utility::Water);
    live.world.insert_resource(st);
    let save = fate_game::mission::save_file(&live.world);
    let back = SaveFile::from_text(&save.to_text().expect("text")).expect("read");
    assert_eq!(back.garage.next_id, 7);
    assert!(Settlements(back.settlements).camp().has(Utility::Water));
    assert_eq!(back.world, Some(id));
}

/// After Mission 1 the camp places its builds (FATE-52): the garage bay and
/// its shelf on the pad (FATE-98), facing the town so the roster opens in
/// front of it, and the grid pylon; the smelter only once the camp has
/// water.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn after_mission_1_the_camp_places_its_bay_pylon_and_with_water_its_smelter() {
    use fate_game::settlement::{Build, CampSite};
    use fate_game::structure::{self, StructureModel};
    for water in [false, true] {
        let mut app = App::new();
        fate_game::scenarios::make("m1.first_host")
            .expect("registered")
            .build(&mut app, 1);
        let drawn = |app: &mut App| -> Vec<String> {
            let mut q = app.world.query::<&StructureModel>();
            let mut v: Vec<String> = q.iter(&app.world).map(|m| m.node.clone()).collect();
            v.sort();
            v
        };
        // Before Mission 1 is done, the camp places nothing.
        assert!(!drawn(&mut app).contains(&"bay".to_string()));
        let mut save = fate_game::mission::save_file(&app.world);
        // Mission 1 done, resumed at its last checkpoint on the camp pad.
        save.unlocks.insert("camp".into());
        let m1 = fate_game::mission::get("m1_first_host").expect("mission 1");
        let m = save.missions.entry(m1.id.clone()).or_default();
        m.complete = true;
        m.checkpoint_beat = m1.beats.len() as u32 - 1;
        m.checkpoint_area = "camp_pad".into();
        if water {
            let mut st = Settlements::default();
            st.grant_camp(Utility::Water);
            save.settlements = st.0;
        }
        fate_game::mission::resume(&mut app, &save);
        let nodes = drawn(&mut app);
        for n in ["bay", "door", "shelf", "grid_pylon"] {
            assert!(nodes.contains(&n.to_string()), "{n} missing: {nodes:?}");
        }
        assert_eq!(nodes.contains(&"smelter".to_string()), water, "{nodes:?}");
        // The pad is in front of the bay's opening, which faces the town,
        // and covers the slot (Mission 1's camp_pad, where the player
        // resumes), 6 m out from the bay.
        let site = app.world.resource::<CampSite>().clone();
        let (build, abs, rot) = &site.slots["garage_pad"][0];
        assert_eq!(*build, Build::Structure("structure.garage_bay".into()));
        let origin = *app.world.resource::<fate_core::WorldOrigin>();
        let at = origin.to_local(WorldPos::new(I64Vec3::ZERO, *abs));
        let slot = at + *rot * Vec3::new(0.0, 0.0, -6.0);
        assert!(structure::on_garage_pad(&mut app.world, slot));
        assert!(!structure::on_garage_pad(
            &mut app.world,
            at + *rot * Vec3::new(0.0, 0.0, 14.0)
        ));
        // The player resumed on the slot, clear of the bay.
        let body = app.world.resource::<fate_game::scavenge::Player>().body;
        let player = app
            .world
            .resource::<physics::Physics>()
            .world
            .body_state(body)
            .pos;
        assert!(
            Vec3::new(player.x - slot.x, 0.0, player.z - slot.z).length() < 1.0,
            "player at {player}, slot at {slot}"
        );
        // Resuming again places none of the camp's builds twice.
        let camp = |app: &mut App| {
            drawn(app)
                .into_iter()
                .filter(|n| ["bay", "door", "shelf", "grid_pylon", "smelter"].contains(&n.as_str()))
                .count()
        };
        let before = camp(&mut app);
        fate_game::mission::resume(&mut app, &save);
        assert_eq!(camp(&mut app), before);
    }
}
