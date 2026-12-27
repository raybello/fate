//! FATE-109 weapon mounts: every drivable vehicle has the mounts its class
//! sets, each one assembles with a weapon on it, the garage fits a weapon to
//! an empty mount of its size and refuses one of the wrong size.

use fate_core::{App, Quat, Vec3};
use fate_game::content;
use fate_game::garage::{self, FieldToolkit};
use fate_game::items::{Inventory, ItemInstance, Rarity};
use fate_game::physics::{self, Physics};
use fate_game::vehicle::{self, Vehicles};
use fate_sim::vehicle::{MountDef, MountSize};
use fate_sim::{
    BodyDesc, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape, groups,
};

/// (vehicle, [(label, size)]) as the class table sets them.
const EXPECTED: &[(&str, &[(&str, MountSize)])] = &[
    ("sedan", &[("HOOD L", MountSize::Light)]),
    ("police_sedan", &[("HOOD L", MountSize::Light)]),
    ("panel_van", &[("ROOF M", MountSize::Medium)]),
    ("ambulance", &[("ROOF M", MountSize::Medium)]),
    ("armoured_van", &[("ROOF M", MountSize::Medium)]),
    ("armoured_car", &[("TURRET H", MountSize::Heavy)]),
    ("cab_truck", &[("FRAME H", MountSize::Heavy)]),
    ("box_truck", &[("ROOF H", MountSize::Heavy)]),
    (
        "city_bus",
        &[
            ("ROOF F M", MountSize::Medium),
            ("ROOF R M", MountSize::Medium),
        ],
    ),
    ("semi_tractor", &[("CAB H", MountSize::Heavy)]),
    (
        "pickup_4x4",
        &[("BED H", MountSize::Heavy), ("HOOD L", MountSize::Light)],
    ),
    (
        "pickup_4x4_art",
        &[("BED H", MountSize::Heavy), ("HOOD L", MountSize::Light)],
    ),
];

fn world() -> App {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    let mut p = app.world.resource_mut::<Physics>();
    let g = p.world.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos: Vec3::new(0.0, -0.5, 0.0),
        ..Default::default()
    });
    let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::new(50.0, 0.5, 50.0)));
    c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
    p.world.add_collider(g, &c);
    app
}

#[test]
fn every_vehicle_has_its_class_mounts() {
    for (id, want) in EXPECTED {
        let def = content::vehicle(&format!("vehicle.{id}")).expect("vehicle");
        let got: Vec<(&str, MountSize)> = def
            .weapon_mounts
            .iter()
            .map(|m| (m.label.as_str(), m.size))
            .collect();
        assert_eq!(&got, want, "{id}");
    }
}

#[test]
fn every_mount_holds_a_weapon() {
    let lib = content::library().expect("parts");
    for (id, _) in EXPECTED {
        let mut def = content::vehicle(&format!("vehicle.{id}")).expect("vehicle");
        let frame = def.frame.clone();
        for m in def.weapon_mounts.clone() {
            if !def.mounts.iter().any(|x| x.anchor == m.anchor) {
                def.mounts.push(MountDef {
                    anchor: m.anchor.clone(),
                    part: "mount.heavy_bed".into(),
                    suffix: String::new(),
                    mirror: false,
                    node: None,
                });
            }
        }
        let mut app = world();
        vehicle::spawn_vehicle(
            &mut app,
            &def,
            &lib,
            Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
        )
        .unwrap_or_else(|e| panic!("{id}: {e}"));
        let v = app.world.resource::<Vehicles>();
        let a = &v.0[0].assembly;
        for m in &def.weapon_mounts {
            let i = a
                .mounted_at(&m.anchor)
                .unwrap_or_else(|| panic!("{id}: nothing at {}", m.anchor));
            // On top of the vehicle: above the frame's origin.
            let y = a.parts[i].pose_vs.pos.y;
            assert!(y > 0.5, "{id} {}: at y {y}", m.anchor);
        }
        assert_eq!(a.parts[0].part_id, frame);
    }
}

fn give(app: &mut App, archetype: &str) -> u64 {
    app.world
        .resource_mut::<Inventory>()
        .add_item(ItemInstance {
            instance_id: 0,
            archetype: archetype.into(),
            rarity: Rarity::Common,
            perks: Vec::new(),
            health: 1.0,
            flags: 0,
        })
}

#[test]
fn the_garage_fits_a_weapon_to_an_empty_mount_of_its_size() {
    let lib = content::library().expect("parts");
    let mut app = world();
    app.world.init_resource::<Inventory>();
    app.world.insert_resource(FieldToolkit(true));
    let def = content::vehicle("vehicle.box_truck").expect("box truck");
    vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        Isometry {
            pos: Vec3::new(0.0, 0.05, 0.0),
            rot: Quat::IDENTITY,
        },
    )
    .expect("assemble");
    app.step_ticks(30);
    let before = garage::weapon_mounts(&app.world, 0);
    assert_eq!(before.len(), 1);
    assert!(before[0].fitted.is_none(), "starts empty");
    let id = give(&mut app, "mount.heavy_bed");
    garage::fit(&mut app.world, 0, &[("ANCHOR_mount_roof", id)]).expect("fits");
    let after = garage::weapon_mounts(&app.world, 0);
    assert_eq!(
        after[0].fitted.as_ref().map(|p| p.part_id.as_str()),
        Some("mount.heavy_bed")
    );
    assert!(
        app.world
            .resource::<Inventory>()
            .items
            .iter()
            .all(|i| i.instance_id != id),
        "the weapon left the inventory"
    );
}

#[test]
fn a_mount_refuses_a_weapon_of_another_size() {
    let lib = content::library().expect("parts");
    let mut app = world();
    app.world.init_resource::<Inventory>();
    app.world.insert_resource(FieldToolkit(true));
    let def = content::vehicle("vehicle.sedan").expect("sedan");
    vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
    )
    .expect("assemble");
    app.step_ticks(30);
    let id = give(&mut app, "mount.heavy_bed");
    let e = garage::fit(&mut app.world, 0, &[("ANCHOR_mount_hood", id)]).expect_err("refused");
    assert!(e.to_string().contains("HOOD L"), "{e}");
}
